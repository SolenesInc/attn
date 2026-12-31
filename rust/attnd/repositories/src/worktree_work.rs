//! Where attn worked: which sessions used which folder, and which folders seeds were worked on in.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::SystemTime;

use attn_garden::garden::{COLLECTION_DISPATCHES, Execution};
use attn_git::checkout::LocalPath;
use attn_git::checkout_coordinator::path_at_or_below;
use attn_git::git::WorktreeState;
use attn_git::{Error, Result};
use attn_protocol::{
    ProfileID, SavedPath, WorktreeLiveSession, WorktreeSeedExecution, WorktreeSessionUse,
    WorktreeWork, WorktreeWorkMessage,
};
use attn_rt::CancelCtx;
use attn_rt::golang::filepath::clean;
use attn_rt::golang::{parse_rfc3339, rfc3339_nano};
use attn_store::Worktree;

use crate::prelude::*;
use attnd_base::repositories::error_of;
use attnd_base::repositories::worktree_surface::normalized;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    let c = &mut f.commands;
    c.machine(
        true,
        |d: Arc<Daemon>, ctx, _: WorktreeWorkMessage| async move {
            Ok(d.worktree_work_here(&d.origin_host(&ctx)).await?)
        },
    );
}

#[derive(Default)]
pub struct MachineWork {
    pub uses: Vec<SessionUse>,
    pub live: Vec<LiveSession>,
    pub executions: Vec<NormalizedExecution>,
}

pub struct SessionUse {
    pub profile: String,
    /// As the session named it.
    pub directory: SavedPath,
    pub last_at: Option<SystemTime>,
}

pub struct LiveSession {
    pub id: String,
    pub directory: String,
    pub last_seen: Option<SystemTime>,
}

pub struct NormalizedExecution {
    pub cwd: String,
    pub repository_root: String,
    pub branch: String,
}

/// An execution of a seed, on the machine that is asked about or on one that is not known.
pub struct SeedExecution {
    pub seed: String,
    pub machine_known: bool,
    pub execution: Execution,
}

#[derive(Default, Clone, Copy)]
pub struct AttnWork {
    pub worked: bool,
    pub last_use: Option<SystemTime>,
}

/// A path that is not on this machine is only cleaned.
async fn normalized_on(here: bool, path: &str) -> String {
    match path.trim() {
        "" => String::new(),
        path if here => normalized(path).await,
        path => clean(path),
    }
}

async fn normalized_saved_on(here: bool, path: &SavedPath, why: &'static str) -> String {
    let trimmed = path.trimmed();
    if trimmed.is_empty() {
        return String::new();
    }
    match here {
        true => normalized(LocalPath::saved_here(&trimmed, why).as_str()).await,
        false => clean(trimmed.as_unverified_str()),
    }
}

pub fn owns_execution(
    worktree: &str,
    main_repo: &str,
    branch: &str,
    execution: &NormalizedExecution,
) -> bool {
    path_at_or_below(&execution.cwd, worktree)
        || (!branch.is_empty()
            && execution.branch == branch
            && !main_repo.is_empty()
            && execution.repository_root == main_repo)
}

/// The branch that git says is checked out, or "" when none is.
pub fn live_branch_of(row: &Worktree, states: &HashMap<String, WorktreeState>) -> String {
    match states.get(&row.path) {
        Some(state) if state.detached => String::new(),
        Some(state) if !state.branch.is_empty() => state.branch.clone(),
        _ => row.branch.clone(),
    }
}

impl MachineWork {
    pub async fn in_worktrees(
        &self,
        rows: &[Worktree],
        states: &HashMap<String, WorktreeState>,
    ) -> HashMap<String, AttnWork> {
        let mut places = Vec::with_capacity(rows.len());
        for row in rows {
            let (root, repo) = (
                normalized(&row.path).await,
                normalized(&row.main_repo).await,
            );
            places.push((row, root, repo, live_branch_of(row, states)));
        }
        let mut worked: HashMap<String, AttnWork> = HashMap::new();
        for used in &self.uses {
            let used_here =
                LocalPath::saved_here(&used.directory, "work_on_this_machine lists no other");
            let directory = normalized(used_here.as_str()).await;
            for (row, root, ..) in &places {
                if path_at_or_below(&directory, root) {
                    let seen = worked.entry(row.path.clone()).or_default();
                    seen.worked = true;
                    seen.last_use = seen.last_use.max(used.last_at);
                }
            }
        }
        for execution in &self.executions {
            for (row, root, repo, branch) in &places {
                if owns_execution(root, repo, branch, execution) {
                    worked.entry(row.path.clone()).or_default().worked = true;
                }
            }
        }
        worked
    }

    /// The live sessions in the folder, and when the last of them was seen.
    pub fn live_in(&self, root: &str) -> (Vec<String>, Option<SystemTime>) {
        let within = self.live.iter();
        let within = within.filter(|session| path_at_or_below(&session.directory, root));
        let mut found = (Vec::new(), None);
        for session in within {
            found.0.push(session.id.clone());
            found.1 = found.1.max(session.last_seen);
        }
        found
    }
}

#[methods]
impl Daemon {
    /// Whether two ids name one machine. An empty one is this machine.
    pub fn same_machine(&self, a: &str, b: &str) -> bool {
        a == b || (self.is_here(a) && self.is_here(b))
    }

    pub async fn work_on_this_machine(self: &Arc<Self>, ctx: &CancelCtx) -> Result<MachineWork> {
        let answer = self.call(ctx, WorktreeWorkMessage::new()).await;
        let answer: WorktreeWork = answer
            .map_err(|err| error_of(err).within("reading where attn worked from the home"))?;
        let at = |text: &Option<String>| text.as_deref().and_then(parse_rfc3339);
        let mut work = MachineWork::default();
        for used in answer.session_uses {
            work.uses.push(SessionUse {
                last_at: at(&used.last_at),
                profile: used.profile_id.into_inner(),
                directory: used.directory,
            });
        }
        for session in answer.live_sessions {
            let live_here =
                LocalPath::saved_here(&session.directory, "the home answers for this machine");
            let directory = normalized(live_here.as_str()).await;
            if !directory.is_empty() {
                work.live.push(LiveSession {
                    last_seen: at(&session.last_seen),
                    id: session.id,
                    directory,
                });
            }
        }
        for execution in answer.seed_executions {
            let here = execution.machine_known;
            work.executions.push(NormalizedExecution {
                cwd: normalized_saved_on(here, &execution.cwd, "the home checked its machine")
                    .await,
                repository_root: normalized_saved_on(
                    here,
                    &execution.repository_root,
                    "the home checked its machine",
                )
                .await,
                branch: execution.branch.trim().into(),
            });
        }
        Ok(work)
    }

    /// The home's answer about the machine `target`.
    pub async fn worktree_work_here(&self, target: &str) -> Result<WorktreeWork> {
        let uses = self.store.session_directory_uses().await;
        let uses =
            uses.map_err(|err| Error::new(format!("reading which sessions worked where: {err}")))?;
        let uses = uses
            .into_iter()
            .filter(|of| !of.directory.is_empty() && self.same_machine(&of.host, target));
        let session_uses = uses.map(|of| WorktreeSessionUse {
            directory: of.directory,
            last_at: of.last_at.map(rfc3339_nano),
            profile_id: ProfileID::new(of.profile),
        });
        let live = self
            .store
            .across_profiles(
                "worktree work report collects live sessions on machine across profiles",
            )
            .sessions("")
            .await
            .into_iter()
            .filter(|session| {
                let host = session.host.as_deref().unwrap_or_default();
                !session.directory.is_empty() && self.same_machine(host, target)
            });
        let live_sessions = live.map(|session| WorktreeLiveSession {
            directory: session.directory,
            id: session.id.into_inner(),
            last_seen: parse_rfc3339(&session.last_seen).map(rfc3339_nano),
        });
        let executions = self.seed_executions(target).await?.into_iter();
        let seed_executions = executions.map(|of| WorktreeSeedExecution {
            cwd: of.execution.cwd,
            repository_root: of.execution.repository_root,
            branch: of.execution.branch,
            machine_known: of.machine_known,
        });
        Ok(WorktreeWork {
            session_uses: session_uses.collect(),
            live_sessions: live_sessions.collect(),
            seed_executions: seed_executions.collect(),
        })
    }

    /// The last execution of each seed, unless it is known to be of another machine.
    pub async fn seed_executions(&self, target: &str) -> Result<Vec<SeedExecution>> {
        let seeds = self.remembered_garden_seeds().await;
        let seeds = seeds.map_err(|err| Error::new(format!("reading seeds: {err}")))?;
        let unread = |err: String| Error::new(format!("reading seed executions: {err}"));
        let dispatches = self.garden_collection(COLLECTION_DISPATCHES).await;
        let dispatches = dispatches.map_err(|err| unread(err.to_string()))?;
        let mut found = Vec::new();
        for seed in &seeds.seeds {
            let id = seed.last_execution_id.as_str().trim();
            if id.is_empty() {
                continue;
            }
            let kept = self.documents.get(&dispatches, id).await;
            let Some(kept) = kept.map_err(|err| unread(err.to_string()))? else {
                continue;
            };
            let execution = match Execution::decode(kept.body.as_bytes()) {
                Ok(execution) => execution,
                Err(err) => {
                    let seed = &seed.id;
                    self.logf(&format!(
                        "worktree sweep: seed {seed} has an unreadable execution: {err}"
                    ));
                    continue;
                }
            };
            let machine = execution.machine.as_deref();
            if machine.is_none_or(|machine| self.same_machine(machine, target)) {
                found.push(SeedExecution {
                    seed: seed.id.clone(),
                    machine_known: machine.is_some(),
                    execution,
                });
            }
        }
        Ok(found)
    }

    async fn normalized_execution(&self, target: &str, of: &SeedExecution) -> NormalizedExecution {
        let here = of.machine_known && self.is_here(target);
        NormalizedExecution {
            cwd: normalized_saved_on(here, &of.execution.cwd, "is_here read its machine").await,
            repository_root: normalized_saved_on(
                here,
                &of.execution.repository_root,
                "is_here read its machine",
            )
            .await,
            branch: of.execution.branch.trim().into(),
        }
    }

    pub async fn seeds_for_worktree(
        &self,
        target: &str,
        main_repo: &str,
        path: &str,
        branch: &str,
    ) -> Result<Vec<String>> {
        let here = self.is_here(target);
        let (path, main_repo) = (
            normalized_on(here, path).await,
            normalized_on(here, main_repo).await,
        );
        let mut seeds = Vec::new();
        for of in self.seed_executions(target).await? {
            let execution = self.normalized_execution(target, &of).await;
            if owns_execution(&path, &main_repo, branch, &execution) {
                seeds.push(of.seed);
            }
        }
        Ok(seeds)
    }
}
