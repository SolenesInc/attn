#![expect(
    clippy::unit_arg,
    reason = "replay helper passes unit return values generically to told()"
)]

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use attn_foundation::setting::SECRET_IN_DATABASE;
use attn_protocol::PR;
use attn_rt::{CancelCtx, golang};
use attn_store::{
    FileActivity, HomeBoundPath, MovedHomeFiles, PRDetails, PathRemap, Result, SavedCheckout,
    Store, WaitingJob, Worktree, WorktreeObservation, WorktreeRemoval, build_moved_home,
    build_moved_outpost, expand_from_home, follow_notebook,
};
use rusqlite::Connection;
use serde_json::{Value, json};

use super::{Given, World, connect, execute, path, time, told};

/// What Go does with the secrets of a moved home where there is no keychain.
fn keep_in_database(tx: &Connection) -> Result<()> {
    let shown = "UPDATE main.settings SET value = ? WHERE key IN (SELECT key FROM main.secrets)";
    tx.execute(shown, [SECRET_IN_DATABASE])?;
    Ok(())
}

/// The object without those of the fields that Go leaves out when they are empty.
fn without_empty(mut object: Value, fields: &[&str]) -> Value {
    let empty = |value: &Value| *value == json!("") || *value == json!(0) || *value == json!(false);
    let object = object.as_object_mut().unwrap();
    object.retain(|name, value| !(fields.contains(&&**name) && empty(value)));
    std::mem::take(object).into()
}

fn worktree(w: Worktree) -> Value {
    let told = json!({
        "path": w.path, "branch": w.branch, "main_repo": w.main_repo,
        "created_at": time(w.created_at), "origin": w.origin, "pinned_at": w.pinned_at,
        "observed_at": w.observed_at, "head_sha": w.head_sha, "detached": w.detached,
        "dirty": w.dirty, "dirty_files": w.dirty_files, "stashes": w.stashes,
        "unpushed": w.unpushed, "merged_signal": w.merged_signal, "prunable": w.prunable,
        "last_activity_at": w.last_activity_at, "refresh_error": w.refresh_error,
        "sweep_status": w.sweep_status, "sweep_reason": w.sweep_reason, "sweep_at": w.sweep_at,
    });
    without_empty(
        told,
        &[
            "pinned_at",
            "observed_at",
            "head_sha",
            "detached",
            "dirty",
            "dirty_files",
            "stashes",
            "unpushed",
            "merged_signal",
            "prunable",
            "last_activity_at",
            "refresh_error",
            "sweep_status",
            "sweep_reason",
            "sweep_at",
        ],
    )
}

pub(super) fn saved_checkout(saved: SavedCheckout) -> Value {
    let setup = saved.setup.iter().map(|of| {
        let mut told = serde_json::to_value(of).unwrap();
        if let Some(setup) = &of.setup {
            told["setup"] = setup.get().into();
        }
        told
    });
    json!({
        "generation": saved.generation, "main_repo": saved.main_repo, "path": saved.path,
        "branch": saved.branch, "phase": saved.phase, "ref": saved.git_ref,
        "commit": saved.commit, "head": saved.head, "git_dir": saved.git_dir,
        "ignored": saved.ignored, "failure": saved.failure, "created_at": time(saved.created_at),
        "owner": saved.owner, "setup": setup.collect::<Vec<_>>(),
        "plugins": {"known": saved.plugins.is_some(), "plugins": saved.plugins.unwrap_or_default()},
    })
}

/// An object with Go's names of the fields.
struct Fields(Value);

impl Fields {
    fn text(&self, name: &str) -> String {
        self.0[name].as_str().unwrap_or_default().into()
    }

    fn flag(&self, name: &str) -> bool {
        self.0[name].as_bool().unwrap_or_default()
    }

    fn number(&self, name: &str) -> i64 {
        self.0[name].as_i64().unwrap_or_default()
    }

    fn time(&self, name: &str) -> Option<std::time::SystemTime> {
        golang::parse_rfc3339(&self.text(name))
    }

    fn texts(&self, name: &str) -> Vec<String> {
        serde_json::from_value(self.0[name].clone()).unwrap_or_default()
    }

    fn setup(&self, name: &str) -> Option<Vec<String>> {
        let setup = Fields(self.0[name].clone());
        setup.flag("Known").then(|| setup.texts("Plugins"))
    }
}

fn given_worktree(given: &mut Given<'_>) -> Worktree {
    let of = Fields(given.take());
    Worktree {
        path: of.text("path"),
        branch: of.text("branch"),
        main_repo: of.text("main_repo"),
        created_at: of.time("created_at"),
        origin: of.text("origin"),
        setup: of.setup("Setup"),
        ..Worktree::default()
    }
}

fn given_observation(given: &mut Given<'_>) -> WorktreeObservation {
    let of = Fields(given.take());
    WorktreeObservation {
        branch: of.text("Branch"),
        head_sha: of.text("HeadSHA"),
        detached: of.flag("Detached"),
        dirty: of.flag("Dirty"),
        dirty_files: of.number("DirtyFiles"),
        stashes: of.number("Stashes"),
        unpushed: of.number("Unpushed"),
        merged_signal: of.text("MergedSignal"),
        prunable: of.flag("Prunable"),
        last_activity_at: of.time("LastActivityAt"),
    }
}

fn given_saved(given: &mut Given<'_>) -> SavedCheckout {
    let of = Fields(given.take());
    SavedCheckout {
        generation: of.text("Generation"),
        main_repo: of.text("MainRepo"),
        path: of.text("Path"),
        branch: of.text("Branch"),
        git_ref: of.text("Ref"),
        commit: of.text("Commit"),
        head: of.text("Head"),
        git_dir: of.text("GitDir"),
        ignored: of.texts("Ignored"),
        owner: of.text("Owner"),
        plugins: of.setup("Plugins"),
        setup: serde_json::from_str::<Option<_>>(&of.0["Setup"].to_string())
            .unwrap()
            .unwrap_or_default(),
        ..SavedCheckout::default()
    }
}

pub(super) fn given_activity(given: &mut Given<'_>) -> FileActivity {
    let of = Fields(given.take());
    FileActivity {
        profile_id: of.text("ProfileID"),
        host: of.text("Host"),
        path: of.text("Path"),
        source: of.text("Source"),
        session_id: attn_protocol::SessionID::new(of.text("SessionID")),
        at: of.time("At").unwrap(),
    }
}

fn home_bound(at: HomeBoundPath) -> Value {
    json!({
        "record": at.record, "id": at.id, "name": at.name, "field": at.field, "path": at.path,
        "profile": at.profile,
    })
}

/// A list of nothing is told as such, and not as null.
fn listed<T>(found: Result<Vec<T>>, tell: impl Fn(T) -> Value) -> Result<Value> {
    Ok(found?.into_iter().map(tell).collect())
}

pub async fn answer(world: &World, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    let store = &world.store;
    if let Some(answer) = worktrees(store, op, given).await {
        return Some(answer);
    }
    if let Some(answer) = pull_requests(store, op, given).await {
        return Some(answer);
    }
    if let Some(answer) = home_move(world, op, given).await {
        return Some(answer);
    }
    others(store, op, given).await.transpose()
}

async fn worktrees(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "AddWorktree" => told(
            store
                .add_worktree(given_worktree(given), given.facts())
                .await,
        ),
        "RemoveWorktree" => told(store.remove_worktree(&given.text(), given.facts()).await),
        "GetWorktree" => Ok(store
            .worktree(&given.text())
            .await
            .map_or(Value::Null, worktree)),
        "ListWorktreesByRepo" => listed(Ok(store.worktrees_of_repo(&given.text()).await), worktree),
        "ListWorktrees" => listed(Ok(store.worktrees().await), worktree),
        "MonitorWorktreeRepository" => told(store.monitor_worktree_repository(&given.text()).await),
        "ForgetWorktreeRepository" => told(
            store
                .forget_worktree_repository(&given.text(), Vec::new())
                .await,
        ),
        "DiscardForgottenWorktreePins" => {
            told(store.discard_forgotten_worktree_pins(&given.text()).await)
        }
        "MonitoredWorktreeRepositories" => told(store.monitored_worktree_repositories().await),
        "ApplyWorktreeInventory" => {
            let [path, branch, head] = [given.text(), given.text(), given.text()];
            let (detached, prunable) = (given.take(), given.take());
            told(
                store
                    .apply_worktree_inventory(&path, &branch, &head, detached, prunable)
                    .await,
            )
        }
        "RecordWorktreeObservation" => {
            let (path, seen) = (given.text(), given_observation(given));
            let now = given.time().unwrap();
            told(store.record_worktree_observation(&path, seen, now).await)
        }
        "RecordWorktreeRefreshError" => told(
            store
                .record_worktree_refresh_error(&given.text(), &given.text())
                .await,
        ),
        "SetWorktreeSweep" => told(
            store
                .set_worktree_sweep(
                    &given.text(),
                    &given.text(),
                    &given.text(),
                    given.time(),
                    |_| Vec::new(),
                )
                .await
                .map(drop),
        ),
        "SetWorktreePin" => told(
            store
                .set_worktree_pin(&given.text(), given.take(), given.time().unwrap())
                .await,
        ),
        "AppendWorktreeSweepLog" => told(
            store
                .append_worktree_sweep_log(given.take(), given.time().unwrap(), Vec::new())
                .await,
        ),
        "WorktreeSweepLog" => told(store.worktree_sweep_log(&given.text(), given.take()).await),
        "SetRepoIntegrationBranch" => {
            let [repo, branch, source] = [given.text(), given.text(), given.text()];
            let now = given.time().unwrap();
            told(
                store
                    .set_repo_integration_branch(&repo, &branch, &source, now)
                    .await,
            )
        }
        "RepoIntegrationBranch" => told(store.repo_integration_branch(&given.text()).await),
        "RecordRepoMergedBranches" => told(
            store
                .record_repo_merged_branches(&given.text(), given.take(), given.time().unwrap())
                .await,
        ),
        "RepoMergedBranches" => told(store.repo_merged_branches(&given.text()).await),
        "MergedSessionPullRequestBranches" => {
            told(store.merged_session_pull_request_branches().await)
        }
        _ => return None,
    })
}

async fn pull_requests(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "ReplacePRsOfHosts" => {
            let mut prs: BTreeMap<String, Vec<PR>> = given.take();
            store
                .replace_prs_of_hosts(&mut prs, |_| Vec::new())
                .await
                .map(|changes| {
                    json!({
                        "appeared": changes.appeared, "updated": changes.updated,
                        "disappeared": changes.disappeared,
                    })
                })
        }
        "ForgetPRsOfHostsOtherThan" => {
            let hosts: HashMap<String, bool> = given.take();
            let kept = hosts.into_iter().filter(|(_, kept)| *kept);
            let kept = kept.map(|(host, _)| host).collect();
            listed(
                store.forget_prs_of_hosts_other_than(kept, "").await,
                Value::from,
            )
        }
        "AddPR" => told(store.add_pr(&mut given.take(), Vec::new()).await),
        "Given.AddPR" => {
            let mut pr = given.take();
            store.add_pr(&mut pr, Vec::new()).await;
            told(pr)
        }
        "ListPRs" => told(store.prs(&given.text()).await),
        "ToggleMutePR" => told(store.toggle_mute_pr(&given.text(), Vec::new()).await),
        "GetPR" => told(store.pr(&given.text()).await),
        "UpdatePRDetails" => {
            let id = given.text();
            let found = PRDetails {
                mergeable: given.take(),
                mergeable_state: given.text(),
                ci_status: given.text(),
                review_status: given.text(),
                head_sha: given.text(),
                head_branch: given.text(),
            };
            store
                .update_pr_details(&id, found, Vec::new())
                .await
                .map(Value::from)
        }
        "ListPRsByRepo" => told(store.prs_of_repo(&given.text()).await),
        "ListPRsByRepoHost" => told(store.prs_of_repo_on(&given.text(), &given.text()).await),
        "GetRepoState" => told(store.repo_state(&given.text()).await),
        "ToggleMuteRepo" => told(store.toggle_mute_repo(&given.text(), Vec::new()).await),
        "SetRepoCollapsed" => told(store.set_repo_collapsed(&given.text(), given.take()).await),
        "ListRepoStates" => told(store.repo_states().await),
        "ToggleMuteAuthor" => told(store.toggle_mute_author(&given.text(), Vec::new()).await),
        "ListAuthorStates" => told(store.author_states().await),
        "MarkPRVisited" => told(store.mark_pr_visited(&given.text(), Vec::new()).await),
        "MarkPRApproved" => told(store.mark_pr_approved(&given.text()).await),
        "SetPRHot" => told(store.set_pr_hot(&given.text(), Vec::new()).await),
        "DecayHeatStates" => told(store.decay_heat_states().await),
        "GetPRsNeedingDetailRefresh" => told(store.prs_needing_detail_refresh().await),
        _ => return None,
    })
}

async fn home_move(world: &World, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    let ctx = CancelCtx::background();
    let done = match op {
        "Snapshot" => {
            let to = PathBuf::from(given.text());
            world.store.home().snapshot(&to, |_| Ok(())).await
        }
        "BuildMovedHome" => {
            let moved = given.take();
            let some = |path: String| (!path.is_empty()).then(|| PathBuf::from(path));
            let files = MovedHomeFiles {
                snapshot: given.text().into(),
                target_home: some(given.text()),
                target_mirror: some(given.text()),
                out: given.text().into(),
            };
            given.text();
            let newest = "SELECT MAX(version) FROM schema_migrations";
            let schema = connect(&path(&world.dir, "home"))
                .query_row(newest, [], |row| row.get(0))
                .unwrap();
            build_moved_home(&ctx, moved, files, schema, keep_in_database).await
        }
        "BuildMovedOutpost" => {
            let (snapshot, out) = (PathBuf::from(given.text()), PathBuf::from(given.text()));
            let statements = world.mirror.clone();
            let open = move |_: &attn_rt::files::Fs, path: &std::path::Path| {
                execute(path, &statements);
                Ok(connect(path))
            };
            build_moved_outpost(&ctx, &snapshot, &out, &given.text(), &given.text(), open).await
        }
        "ExpandFromHome" => return Some(told(expand_from_home(&given.text(), &given.text()))),
        "FollowNotebook" => {
            let (path, remaps): (String, Vec<PathRemap>) = (given.text(), given.take());
            let moved = follow_notebook(&path, &remaps);
            let follows = moved.is_some();
            return Some(told((moved.unwrap_or_default(), follows)));
        }
        _ => return None,
    };
    Some(done.map(|()| Value::Null))
}

async fn others(store: &Store, op: &str, given: &mut Given<'_>) -> Result<Option<Value>> {
    let terminals = store.machine();
    let answer = match op {
        "BeginSavingCheckout" => {
            let (saved, now) = (given_saved(given), given.time().unwrap());
            told(store.begin_saving_checkout(saved, now).await?)
        }
        "RecordSavedCheckout" => {
            let (saved, now) = (given_saved(given), given.time().unwrap());
            told(store.record_saved_checkout(saved, now).await?)
        }
        "MoveSavedCheckout" => {
            let [id, from, to, why] = [given.text(), given.text(), given.text(), given.text()];
            let now = given.time().unwrap();
            told(
                store
                    .move_saved_checkout(&id, &from, &to, &why, now)
                    .await?,
            )
        }
        "NoteSavedCheckoutFailure" => {
            let [id, why] = [given.text(), given.text()];
            let now = given.time().unwrap();
            told(store.note_saved_checkout_failure(&id, &why, now).await?)
        }
        "ForgetSavedCheckout" => told(store.forget_saved_checkout(&given.text()).await?),
        "SetSavedCheckoutOwner" => {
            let [id, owner] = [given.text(), given.text()];
            let now = given.time().unwrap();
            told(store.set_saved_checkout_owner(&id, &owner, now).await?)
        }
        "MarkSavedCheckoutRemoved" => {
            let (id, now) = (given.text(), given.time().unwrap());
            let job = WaitingJob::new("worktree_removed", String::new());
            let removed_job = job.id.clone();
            let removal = WorktreeRemoval {
                path: String::new(),
                generation: Some(id),
                facts: Vec::new(),
                job,
            };
            let removed = store.finish_worktree_removal(removal, now).await?;
            store.delete_job(&removed_job).await?;
            told(removed.superseded)
        }
        "SavedCheckoutsFor" => {
            let [repo, path, branch] = [given.text(), given.text(), given.text()];
            let found = store
                .across_profiles("play")
                .saved_checkouts_for(&repo, &path, &branch)
                .await;
            listed(found, saved_checkout)
        }
        "UnsettledSavedCheckouts" => {
            listed(store.unsettled_saved_checkouts().await, saved_checkout)
        }
        "SavedCheckouts" => listed(
            store
                .across_profiles("play")
                .saved_checkouts(&given.text())
                .await,
            saved_checkout,
        ),
        "RecordFileActivity" => told(
            store
                .across_profiles("play")
                .record_file_activity(given_activity(given))
                .await,
        ),
        "CatchUpFileActivity" => told(
            store
                .across_profiles("play")
                .catch_up_file_activity(given_activity(given))
                .await,
        ),
        "GetRecentFiles" => told(
            store
                .across_profiles("play")
                .recent_files(&given.text())
                .await,
        ),
        "DeleteFileActivity" => {
            let [profile, host] = [given.text(), given.text()];
            let paths = given.0.by_ref().map(|path| path.as_str().unwrap().into());
            let paths = paths.collect();
            told(
                store
                    .across_profiles("play")
                    .delete_file_activity(&profile, &host, paths)
                    .await,
            )
        }
        "UpsertRecentLocation" => {
            let [profile, host, path, root] =
                [given.text(), given.text(), given.text(), given.text()];
            told(
                store
                    .across_profiles("play")
                    .upsert_recent_location(&profile, &host, &path, &root)
                    .await,
            )
        }
        "GetRecentLocations" => {
            let (profile, limit): (String, i64) = (given.text(), given.take());
            let limit = limit.max(0) as usize;
            told(
                store
                    .across_profiles("play")
                    .recent_locations(&profile, limit, given.take())
                    .await,
            )
        }
        "GetAllRecentLocations" => {
            let limit = given.take::<i64>().max(0) as usize;
            told(store.all_recent_locations(limit, given.take()).await)
        }
        "UnfinishedOutpostTerminals" => {
            told(store.unfinished_outpost_terminals(&given.text()).await?)
        }
        "SaveAdapterTerminal" => told(
            terminals
                .save_adapter_terminal(&given.text(), &given.text())
                .await?,
        ),
        "DeleteAdapterTerminal" => told(terminals.delete_adapter_terminal(&given.text()).await?),
        "AdapterTerminalOwner" => {
            let owner = terminals.adapter_terminal_owner(&given.text()).await?;
            let known = owner.is_some();
            told((owner.unwrap_or_default(), known))
        }
        "AdapterTerminals" => told(terminals.adapter_terminals().await?),
        "HomeBoundPaths" => listed(store.home_bound_paths().await, home_bound),
        _ => return Ok(None),
    };
    answer.map(Some)
}
