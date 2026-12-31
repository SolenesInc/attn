//! The pull requests of store.go, and the repositories and authors that are muted.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use attn_foundation::protocol::{
    HEAT_COLD_INTERVAL, HEAT_HOT_DURATION, HEAT_HOT_INTERVAL, HEAT_WARM_DURATION,
    HEAT_WARM_INTERVAL, PrId, format_pr_id, timestamp_time,
};
use attn_protocol::{AuthorState, HeatState, PR, PRRole, RepoState};
use attn_rt::bus::Event;
use attn_rt::golang::{self, rfc3339_local};
use rusqlite::{Connection, params};

use crate::bus::append_facts_for_ids;
use crate::error::{Doing, Result};
use crate::files::Files;
use crate::sql::{Row, Sql};
use crate::store::Store;

const SELECT_PRS: &str = "SELECT id, host, repo, number, title, url, author, role, state, reason,
	muted, details_fetched, details_fetched_at,
	mergeable, mergeable_state, ci_status, review_status, head_sha, head_branch, comment_count,
	approved_by_me, heat_state, last_heat_activity_at, merge_queue_state, merge_queue_position
	FROM prs";

/// The ids of the pull requests that a poll changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PRChanges {
    pub appeared: Vec<String>,
    pub updated: Vec<String>,
    pub disappeared: Vec<String>,
}

/// What a look at one pull request finds beyond what the list of them says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PRDetails {
    pub mergeable: Option<bool>,
    pub mergeable_state: String,
    pub ci_status: String,
    pub review_status: String,
    pub head_sha: String,
    pub head_branch: String,
}

fn text(text: &Option<String>) -> &str {
    text.as_deref().unwrap_or_default()
}

/// An empty text is stored as none.
fn or_null(value: &Option<String>) -> Option<&str> {
    Some(text(value)).filter(|text| !text.is_empty())
}

/// The id, and the host, repository and number, are made from each other where one lacks.
fn normalize_identity(pr: &mut PR) {
    if (pr.host.is_empty() || !pr.id.contains(':'))
        && let Ok(id) = PrId::parse(&pr.id)
    {
        if pr.host.is_empty() {
            pr.host = id.host;
        }
        if pr.repo.is_empty() {
            pr.repo = id.repo;
        }
        if pr.number == 0 {
            pr.number = id.number;
        }
        if !pr.id.contains(':') {
            pr.id = format_pr_id(&pr.host, &pr.repo, pr.number);
        }
    }
    if pr.host.is_empty() {
        pr.host = "github.com".into();
    }
    if pr.id.is_empty() && !pr.repo.is_empty() && pr.number != 0 {
        pr.id = format_pr_id(&pr.host, &pr.repo, pr.number);
    }
}

fn pull_request(row: &Row) -> rusqlite::Result<PR> {
    let is_one = |column| Ok::<_, rusqlite::Error>(row.get::<i64>(column)? == 1);
    let heat: Option<String> = row.get(21)?;
    let mut pr = PR {
        id: row.get(0)?,
        host: row.get(1)?,
        repo: row.get(2)?,
        number: row.get(3)?,
        title: row.get(4)?,
        url: row.get(5)?,
        author: row.get(6)?,
        role: PRRole::from_wire(row.get::<String>(7)?),
        state: row.get(8)?,
        reason: row.get(9)?,
        muted: is_one(10)?,
        details_fetched: is_one(11)?,
        details_fetched_at: row.get(12)?,
        mergeable: row.get::<Option<i64>>(13)?.map(|mergeable| mergeable == 1),
        mergeable_state: row.get(14)?,
        ci_status: row.get(15)?,
        review_status: row.get(16)?,
        head_sha: row.get(17)?,
        head_branch: row.get(18)?,
        comment_count: Some(row.get(19)?),
        approved_by_me: is_one(20)?,
        heat_state: Some(
            or_null(&heat)
                .map(HeatState::from_wire)
                .unwrap_or(HeatState::Cold),
        ),
        last_heat_activity_at: row.get(22)?,
        merge_queue_state: row.get(23)?,
        merge_queue_position: row.get(24)?,
        has_new_changes: false,
    };
    normalize_identity(&mut pr);
    Ok(pr)
}

fn readable(
    home: &Connection,
    only: &str,
    params: impl rusqlite::Params,
) -> rusqlite::Result<Vec<PR>> {
    let query = format!("{SELECT_PRS}{only}");
    home.readable(&query, params, pull_request)
}

fn every(tx: &Connection) -> rusqlite::Result<Vec<PR>> {
    tx.all(&format!("{SELECT_PRS} ORDER BY id"), [], pull_request)
}

fn compare(before: &[PR], after: &[PR]) -> Result<PRChanges> {
    let mut left: HashMap<&str, &PR> = before.iter().map(|pr| (&*pr.id, pr)).collect();
    let mut changes = PRChanges::default();
    for pr in after {
        match left.remove(&*pr.id) {
            None => changes.appeared.push(pr.id.clone()),
            Some(previous) if golang::json(previous)? != golang::json(pr)? => {
                changes.updated.push(pr.id.clone());
            }
            Some(_) => {}
        }
    }
    let gone = before.iter().filter(|pr| left.contains_key(&*pr.id));
    changes.disappeared = gone.map(|pr| pr.id.clone()).collect();
    Ok(changes)
}

/// What a poll does not say stays as it was stored.
fn keep_stored(pr: &mut PR, stored: &PR) {
    pr.muted = stored.muted;
    pr.approved_by_me = stored.approved_by_me;
    if pr.host.is_empty() {
        pr.host.clone_from(&stored.host);
    }
    if stored.details_fetched {
        pr.details_fetched = true;
        pr.details_fetched_at.clone_from(&stored.details_fetched_at);
        pr.mergeable = stored.mergeable;
        pr.mergeable_state.clone_from(&stored.mergeable_state);
        pr.ci_status.clone_from(&stored.ci_status);
        pr.review_status.clone_from(&stored.review_status);
    }
    if text(&pr.head_sha).is_empty() {
        pr.head_sha.clone_from(&stored.head_sha);
    }
    if text(&pr.head_branch).is_empty() {
        pr.head_branch.clone_from(&stored.head_branch);
    }
    if pr
        .heat_state
        .as_ref()
        .is_none_or(|heat| *heat == HeatState::Cold)
    {
        pr.heat_state.clone_from(&stored.heat_state);
        pr.last_heat_activity_at
            .clone_from(&stored.last_heat_activity_at);
    }
}

fn save(tx: &Connection, pr: &mut PR) -> rusqlite::Result<()> {
    normalize_identity(pr);
    tx.exec(
        "INSERT INTO prs (id, host, repo, number, title, url, author, role, state, reason, muted, details_fetched, details_fetched_at, mergeable, mergeable_state, ci_status, review_status, head_sha, head_branch, comment_count, approved_by_me, heat_state, last_heat_activity_at, merge_queue_state, merge_queue_position)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT(id) DO UPDATE SET
			host=excluded.host,
			repo=excluded.repo,
			number=excluded.number,
			title=excluded.title,
			url=excluded.url,
			author=excluded.author,
			role=excluded.role,
			state=excluded.state,
			reason=excluded.reason,
			muted=excluded.muted,
			details_fetched=excluded.details_fetched,
			details_fetched_at=excluded.details_fetched_at,
			mergeable=excluded.mergeable,
			mergeable_state=excluded.mergeable_state,
			ci_status=excluded.ci_status,
			review_status=excluded.review_status,
			head_sha=excluded.head_sha,
			head_branch=excluded.head_branch,
			comment_count=excluded.comment_count,
			approved_by_me=excluded.approved_by_me,
			heat_state=excluded.heat_state,
			last_heat_activity_at=excluded.last_heat_activity_at,
			merge_queue_state=excluded.merge_queue_state,
			merge_queue_position=excluded.merge_queue_position
		WHERE prs.host IS NOT excluded.host OR
			prs.repo IS NOT excluded.repo OR
			prs.number IS NOT excluded.number OR
			prs.title IS NOT excluded.title OR
			prs.url IS NOT excluded.url OR
			prs.author IS NOT excluded.author OR
			prs.role IS NOT excluded.role OR
			prs.state IS NOT excluded.state OR
			prs.reason IS NOT excluded.reason OR
			prs.muted IS NOT excluded.muted OR
			prs.details_fetched IS NOT excluded.details_fetched OR
			prs.details_fetched_at IS NOT excluded.details_fetched_at OR
			prs.mergeable IS NOT excluded.mergeable OR
			prs.mergeable_state IS NOT excluded.mergeable_state OR
			prs.ci_status IS NOT excluded.ci_status OR
			prs.review_status IS NOT excluded.review_status OR
			prs.head_sha IS NOT excluded.head_sha OR
			prs.head_branch IS NOT excluded.head_branch OR
			prs.comment_count IS NOT excluded.comment_count OR
			prs.approved_by_me IS NOT excluded.approved_by_me OR
			prs.heat_state IS NOT excluded.heat_state OR
			prs.last_heat_activity_at IS NOT excluded.last_heat_activity_at OR
			prs.merge_queue_state IS NOT excluded.merge_queue_state OR
			prs.merge_queue_position IS NOT excluded.merge_queue_position",
        params![
            pr.id,
            pr.host,
            pr.repo,
            pr.number,
            pr.title,
            pr.url,
            pr.author,
            pr.role.as_str(),
            pr.state,
            pr.reason,
            pr.muted,
            pr.details_fetched,
            or_null(&pr.details_fetched_at),
            pr.mergeable,
            or_null(&pr.mergeable_state),
            or_null(&pr.ci_status),
            or_null(&pr.review_status),
            or_null(&pr.head_sha),
            or_null(&pr.head_branch),
            pr.comment_count.unwrap_or_default(),
            pr.approved_by_me,
            pr.heat_state
                .as_ref()
                .map_or(HeatState::Cold.as_str(), HeatState::as_str),
            or_null(&pr.last_heat_activity_at),
            or_null(&pr.merge_queue_state),
            pr.merge_queue_position,
        ],
    )
    .map(drop)
}

/// What the user saw of a pull request at the last visit.
struct Seen {
    head_sha: String,
    comments: i64,
    ci_status: String,
}

impl Seen {
    fn differs_from(&self, pr: &PR) -> bool {
        let head = text(&pr.head_sha);
        if !head.is_empty() && !self.head_sha.is_empty() && head != self.head_sha {
            return true;
        }
        if pr.comment_count.unwrap_or_default() > self.comments {
            return true;
        }
        let settled = matches!(text(&pr.ci_status), "success" | "failure");
        (pr.role == PRRole::Author || pr.approved_by_me) && self.ci_status == "pending" && settled
    }
}

fn refresh_interval(pr: &PR) -> Duration {
    match pr.heat_state {
        Some(HeatState::Hot) => HEAT_HOT_INTERVAL,
        Some(HeatState::Warm) => HEAT_WARM_INTERVAL,
        _ => HEAT_COLD_INTERVAL,
    }
}

impl Files<'_> {
    fn now(&self) -> String {
        rfc3339_local(self.store.clock.wall())
    }

    fn replace_prs(
        &self,
        given: &mut BTreeMap<String, Vec<PR>>,
        facts: impl FnOnce(&PRChanges) -> Vec<Event>,
    ) -> Result<PRChanges> {
        let tx = self.begin()?;
        let before = every(&tx)?;
        let mut left: HashMap<&str, &PR> = before.iter().map(|pr| (&*pr.id, pr)).collect();
        for pr in given.values_mut().flatten() {
            normalize_identity(pr);
            if let Some(stored) = left.get(&*pr.id) {
                keep_stored(pr, stored);
            }
            save(&tx, pr)?;
            left.remove(&*pr.id);
        }
        for (id, pr) in left {
            if given.contains_key(&pr.host) {
                tx.exec("DELETE FROM prs WHERE id = ?", [id])?;
            }
        }
        let changes = compare(&before, &every(&tx)?)?;
        self.append_home_facts(&facts(&changes))?;
        tx.commit()?;
        Ok(changes)
    }

    fn add_pr(&self, pr: &mut PR, facts: &[Event]) -> Result<()> {
        let tx = self.begin()?;
        save(&tx, pr)?;
        self.append_home_facts(facts)?;
        Ok(tx.commit()?)
    }

    fn forget_prs(&self, kept: &HashSet<String>, fact: &str) -> Result<Vec<String>> {
        let tx = self.begin()?;
        let pair = |row: &Row| Ok((row.get(0)?, row.get(1)?));
        let known: Vec<(String, String)> = tx.all("SELECT id, host FROM prs", [], pair)?;
        let forgotten = known.into_iter().filter(|(_, host)| !kept.contains(host));
        let forgotten: Vec<String> = forgotten.map(|(id, _)| id).collect();
        for id in &forgotten {
            tx.exec("DELETE FROM prs WHERE id = ?", [id])?;
        }
        append_facts_for_ids(&tx, fact, &forgotten, self.store.clock.wall())?;
        tx.commit()?;
        Ok(forgotten)
    }

    fn prs_last_seen(&self) -> HashMap<String, Seen> {
        let seen = |row: &Row| {
            let seen = Seen {
                head_sha: row.get::<Option<String>>(1)?.unwrap_or_default(),
                comments: row.get::<Option<i64>>(2)?.unwrap_or_default(),
                ci_status: row.get::<Option<String>>(3)?.unwrap_or_default(),
            };
            Ok((row.get(0)?, seen))
        };
        let query = "SELECT pr_id, last_seen_sha, last_seen_comment_count, last_seen_ci_status FROM pr_interactions";
        let doing = "ListPRs: failed to read pr_interactions";
        let rows = self.readable_or_log(self.home(), doing, query, seen);
        rows.into_iter().collect()
    }

    fn list_prs(&self, state: &str) -> Result<Vec<PR>> {
        let mut prs = match state {
            "" => readable(self.home(), "", [])?,
            state => readable(self.home(), " WHERE state = ?", [state])?,
        };
        let seen = self.prs_last_seen();
        for pr in &mut prs {
            if let Some(seen) = seen.get(&pr.id) {
                pr.has_new_changes = seen.differs_from(pr);
            }
        }
        prs.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(prs)
    }

    fn update_pr_details(&self, id: &str, found: &PRDetails, facts: &[Event]) -> Result<bool> {
        let now = self.now();
        let updating = || format!("update details for {id}");
        let tx = self.begin().doing(updating)?;
        tx.exec(
            "UPDATE prs SET heat_state = ?, last_heat_activity_at = ? WHERE id = ? AND head_sha IS NOT NULL AND head_sha != '' AND head_sha IS NOT ?",
            [HeatState::Hot.as_str(), &now, id, &found.head_sha],
        ).doing(|| format!("heat {id} on a new head"))?;
        let stamp = "UPDATE prs SET details_fetched_at = ? WHERE id = ?";
        tx.exec(stamp, [&*now, id])
            .doing(|| format!("stamp details for {id}"))?;
        let updated = tx.exec(
            "UPDATE prs SET details_fetched = 1, mergeable = ?1, mergeable_state = ?2, ci_status = ?3, review_status = ?4, head_sha = ?5, head_branch = ?6
		WHERE id = ?7 AND NOT (details_fetched = 1 AND mergeable IS ?1 AND mergeable_state IS ?2 AND ci_status IS ?3 AND review_status IS ?4 AND head_sha IS ?5 AND head_branch IS ?6)",
            params![
                found.mergeable,
                found.mergeable_state,
                found.ci_status,
                found.review_status,
                found.head_sha,
                found.head_branch,
                id
            ],
        ).doing(updating)?;
        if updated == 1 {
            self.append_home_facts(facts)?;
        }
        tx.commit().doing(updating)?;
        Ok(updated == 1)
    }

    /// What of a pull request a visit remembers.
    fn seen_now(&self, id: &str) -> Result<Seen> {
        let query = "SELECT head_sha, comment_count, ci_status FROM prs WHERE id = ?";
        let seen = self.home().one(query, [id], |row| {
            Ok(Seen {
                head_sha: row.get::<Option<String>>(0)?.unwrap_or_default(),
                comments: row.get(1)?,
                ci_status: row.get::<Option<String>>(2)?.unwrap_or_default(),
            })
        });
        Ok(seen?)
    }

    fn mark_pr_visited(&self, id: &str) {
        let Ok(seen) = self.seen_now(id) else {
            return;
        };
        self.exec_log(
            self.home(),
            "INSERT INTO pr_interactions (pr_id, last_visited_at, last_seen_sha, last_seen_comment_count, last_seen_ci_status)
		VALUES (?, ?, ?, ?, ?)
		ON CONFLICT(pr_id) DO UPDATE SET
			last_visited_at = excluded.last_visited_at,
			last_seen_sha = excluded.last_seen_sha,
			last_seen_comment_count = excluded.last_seen_comment_count,
			last_seen_ci_status = excluded.last_seen_ci_status",
            params![id, self.now(), seen.head_sha, seen.comments, seen.ci_status],
        );
    }

    fn mark_pr_approved(&self, id: &str) {
        let Ok(seen) = self.seen_now(id) else {
            return;
        };
        let now = self.now();
        self.exec_log(
            self.home(),
            "INSERT INTO pr_interactions (pr_id, last_visited_at, last_approved_at, last_seen_sha, last_seen_comment_count, last_seen_ci_status)
		VALUES (?, ?, ?, ?, ?, ?)
		ON CONFLICT(pr_id) DO UPDATE SET
			last_visited_at = excluded.last_visited_at,
			last_approved_at = excluded.last_approved_at,
			last_seen_sha = excluded.last_seen_sha,
			last_seen_comment_count = excluded.last_seen_comment_count,
			last_seen_ci_status = excluded.last_seen_ci_status",
            params![id, now, now, seen.head_sha, seen.comments, seen.ci_status],
        );
        let approve = "UPDATE prs SET approved_by_me = 1 WHERE id = ?";
        self.exec_log(self.home(), approve, [id]);
    }

    fn prs_needing_details(&self) -> Result<Vec<PR>> {
        let query = "SELECT repo FROM repos WHERE muted = 1";
        let doing = "GetPRsNeedingDetailRefresh: failed to query muted repos";
        let repo = |row: &Row| row.get(0);
        let muted: Vec<String> = self.readable_or_log(self.home(), doing, query, repo);
        let now = self.store.clock.wall();
        let mut prs = readable(self.home(), " WHERE muted = 0", [])?;
        prs.retain(|pr| {
            let due = || {
                let fetched = timestamp_time(text(&pr.details_fetched_at));
                fetched.is_none_or(|at| {
                    now.duration_since(at).unwrap_or_default() > refresh_interval(pr)
                })
            };
            !muted.contains(&pr.repo) && (!pr.details_fetched || due())
        });
        Ok(prs)
    }
}

impl Store {
    /// For a write that answers nothing and logs what fails.
    async fn write_home(&self, facts: Vec<Event>, write: impl FnOnce(&Files) + Send + 'static) {
        let write = move |files: &mut Files| {
            let tx = files.begin()?;
            write(files);
            files.append_home_facts(&facts)?;
            Ok(tx.commit()?)
        };
        self.0.or_log("exec error", self.0.locked(write).await);
    }

    /// Stores what a poll found on each host, and drops the others of those hosts. The given ones get what was stored of
    /// them and the poll does not say.
    pub async fn replace_prs_of_hosts(
        &self,
        prs: &mut BTreeMap<String, Vec<PR>>,
        facts: impl FnOnce(&PRChanges) -> Vec<Event> + Send + 'static,
    ) -> Result<PRChanges> {
        let mut given = prs.clone();
        let replace = move |files: &mut Files| {
            let changes = files.replace_prs(&mut given, facts);
            Ok((given, changes))
        };
        let (given, changes) = self.0.locked(replace).await?;
        *prs = given;
        changes
    }

    /// The ids of those that it dropped.
    pub async fn forget_prs_of_hosts_other_than(
        &self,
        hosts: HashSet<String>,
        fact: &'static str,
    ) -> Result<Vec<String>> {
        self.0
            .locked(move |files| files.forget_prs(&hosts, fact))
            .await
    }

    /// The given one gets the id and the host that it lacked.
    pub async fn add_pr(&self, pr: &mut PR, facts: Vec<Event>) {
        let mut given = pr.clone();
        let add = move |files: &mut Files| {
            let added = files.add_pr(&mut given, &facts);
            Ok((given, added))
        };
        let added = self.0.locked(add).await.and_then(|(given, added)| {
            *pr = given;
            added
        });
        self.0.or_log("AddPR", added);
    }

    /// Those in one state, or all, and whether each has something that the user has not seen.
    pub async fn prs(&self, state: &str) -> Vec<PR> {
        let state = state.to_string();
        let read = self.0.read(move |files| files.list_prs(&state));
        read.await.unwrap_or_default()
    }

    pub async fn toggle_mute_pr(&self, id: &str, facts: Vec<Event>) {
        let failed = format!("ToggleMutePR: failed for PR {id}");
        let id = id.to_string();
        let toggle = move |files: &mut Files| {
            let query = "UPDATE prs SET muted = NOT muted WHERE id = ?";
            files.exec_with_facts(query, [id], &facts)?;
            Ok(())
        };
        self.0.or_log(failed, self.0.locked(toggle).await);
    }

    pub async fn pr(&self, id: &str) -> Option<PR> {
        let id = id.to_string();
        let read = move |files: &Files| {
            let query = format!("{SELECT_PRS} WHERE id = ?");
            Ok(files.home().one(&query, [id], pull_request)?)
        };
        self.0.read(read).await.ok()
    }

    /// Whether anything of them is new. A new head makes the pull request hot.
    pub async fn update_pr_details(
        &self,
        id: &str,
        found: PRDetails,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let id = id.to_string();
        self.0
            .locked(move |files| files.update_pr_details(&id, &found, &facts))
            .await
    }

    pub async fn prs_of_repo(&self, repo: &str) -> Vec<PR> {
        let repo = repo.to_string();
        let read = move |files: &Files| Ok(readable(files.home(), " WHERE repo = ?", [repo])?);
        self.0.read(read).await.unwrap_or_default()
    }

    pub async fn prs_of_repo_on(&self, repo: &str, host: &str) -> Vec<PR> {
        let of = [repo.to_string(), host.to_string()];
        let read = move |files: &Files| {
            let only = " WHERE repo = ? AND host = ?";
            Ok(readable(files.home(), only, of)?)
        };
        self.0.read(read).await.unwrap_or_default()
    }

    async fn query_repo_states(&self, only: &'static str, of: Vec<String>) -> Vec<RepoState> {
        let read = move |files: &Files| {
            let query = format!("SELECT repo, muted, collapsed FROM repos{only}");
            let of = rusqlite::params_from_iter(of);
            Ok(files.home().readable(&query, of, |row| {
                Ok(RepoState {
                    repo: row.get(0)?,
                    muted: row.get::<i64>(1)? == 1,
                    collapsed: row.get::<i64>(2)? == 1,
                })
            })?)
        };
        self.0.read(read).await.unwrap_or_default()
    }

    pub async fn repo_state(&self, repo: &str) -> Option<RepoState> {
        let found = self.query_repo_states(" WHERE repo = ?", vec![repo.into()]);
        found.await.pop()
    }

    pub async fn repo_states(&self) -> Vec<RepoState> {
        self.query_repo_states("", Vec::new()).await
    }

    pub async fn toggle_mute_repo(&self, repo: &str, facts: Vec<Event>) {
        let repo = repo.to_string();
        self.write_home(facts, move |files| {
            let query = "INSERT OR IGNORE INTO repos (repo, muted, collapsed) VALUES (?, 0, 0)";
            files.exec_log(files.home(), query, [&repo]);
            let query = "UPDATE repos SET muted = NOT muted WHERE repo = ?";
            files.exec_log(files.home(), query, [&repo]);
        })
        .await;
    }

    pub async fn set_repo_collapsed(&self, repo: &str, collapsed: bool) {
        let repo = repo.to_string();
        self.write_home(Vec::new(), move |files| {
            let query = "INSERT OR IGNORE INTO repos (repo, muted, collapsed) VALUES (?, 0, 0)";
            files.exec_log(files.home(), query, [&repo]);
            let query = "UPDATE repos SET collapsed = ? WHERE repo = ?";
            files.exec_log(files.home(), query, params![collapsed, repo]);
        })
        .await;
    }

    pub async fn toggle_mute_author(&self, author: &str, facts: Vec<Event>) {
        let author = author.to_string();
        self.write_home(facts, move |files| {
            let query = "INSERT OR IGNORE INTO authors (author, muted) VALUES (?, 0)";
            files.exec_log(files.home(), query, [&author]);
            let query = "UPDATE authors SET muted = NOT muted WHERE author = ?";
            files.exec_log(files.home(), query, [&author]);
        })
        .await;
    }

    pub async fn author_states(&self) -> Vec<AuthorState> {
        let read = |files: &Files| {
            let query = "SELECT author, muted FROM authors";
            Ok(files.home().readable(query, [], |row| {
                Ok(AuthorState {
                    author: row.get(0)?,
                    muted: row.get::<i64>(1)? == 1,
                })
            })?)
        };
        self.0.read(read).await.unwrap_or_default()
    }

    /// The user looked at it: nothing of it is new any more.
    pub async fn mark_pr_visited(&self, id: &str, facts: Vec<Event>) {
        let id = id.to_string();
        self.write_home(facts, move |files| files.mark_pr_visited(&id))
            .await;
    }

    pub async fn mark_pr_approved(&self, id: &str) {
        let id = id.to_string();
        self.write_home(Vec::new(), move |files| files.mark_pr_approved(&id))
            .await;
    }

    /// A hot pull request is looked at more often.
    pub async fn set_pr_hot(&self, id: &str, facts: Vec<Event>) {
        let id = id.to_string();
        self.write_home(facts, move |files| {
            let query = "UPDATE prs SET heat_state = ?, last_heat_activity_at = ? WHERE id = ?";
            files.exec_log(
                files.home(),
                query,
                [HeatState::Hot.as_str(), &files.now(), &id],
            );
        })
        .await;
    }

    pub async fn decay_heat_states(&self) {
        self.write_home(Vec::new(), |files| {
            let now = files.store.clock.wall();
            for (from, to, after) in [
                (HeatState::Hot.as_str(), HeatState::Warm.as_str(), HEAT_HOT_DURATION),
                (HeatState::Warm.as_str(), HeatState::Cold.as_str(), HEAT_WARM_DURATION),
            ] {
                let query = "UPDATE prs SET heat_state = ? WHERE heat_state = ? AND last_heat_activity_at < ?";
                files.exec_log(files.home(), query, [to, from, &rfc3339_local(now - after)]);
            }
        }).await;
    }

    pub async fn prs_needing_detail_refresh(&self) -> Vec<PR> {
        let read = self.0.read(|files| files.prs_needing_details());
        read.await.unwrap_or_default()
    }
}
