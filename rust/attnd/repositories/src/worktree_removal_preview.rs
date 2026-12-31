use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_git::checkout_coordinator::{CheckoutKey, CheckoutLease, path_at_or_below};
use attn_git::disk::Walk;
use attn_git::git::{ChangedWork, Unsaved, WorktreeState};
use attn_git::git_executor::GitLane;
use attn_git::{Cause, Error, Result, disk};
use attn_machine::machinehealth::DISK_FREE;
use attn_machine::machinevitals::{Disk, read_process_command, read_process_paths};
use attn_protocol::{
    Response, WorktreeRemovalAction, WorktreeRemovalDecision, WorktreeRemovalPreview,
    WorktreeRemovalPreviewMessage, WorktreeRemovalPreviewProgress,
    WorktreeRemovalPreviewProgressEvent, WorktreeRemovalPreviewResultEvent, WorktreeRemovalVolume,
};
use attn_rt::golang::filepath::base;
use attn_rt::golang::{parse_rfc3339, rfc3339};
use attn_rt::receive::{Beside, From, Recovery, Rules, Scope, SocketCaller, within_profile};
use attn_rt::socket::Conn;
use attn_rt::{CancelCtx, files, pausepoint};
use attn_store::worktree_removal_policy::{
    LOW_SPACE, RECENT_USE_FLOOR, RemovalCandidate, RemovalDecision, WorktreeHold, idle_days,
    may_go, plan_worktree_removals, space_gb,
};
use attn_store::worktree_verdict::{
    CONTENTS_RECHECK, held_for_contents, kept_for_contents, kept_verdict,
};
use attn_store::*;
use tokio::sync::mpsc;

use crate::prelude::*;
use crate::worktree_sweep_start::{SweepStart, merged};
use crate::worktree_work::{AttnWork, MachineWork, live_branch_of};
use attnd_base::pausepoints::WORKTREE_CONTENTS_READ;
use attnd_base::repositories::worktree_recovery::WorktreeAccess;
use attnd_base::repositories::worktree_saved::{KeptCheckout, RemovalFailure};
use attnd_base::repositories::worktree_surface::normalized;
use attnd_base::repositories::worktree_unrecoverable::observing;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const ADDED_OUTSIDE_ATTN_REASON: &str =
    "git lists it but no attn session or seed ever worked in it, so it stays until you remove it";

type Progress<'a> = &'a (dyn Fn(WorktreeRemovalPreviewProgress) + Send + Sync);

/// Who asks which worktrees may go.
pub enum Decider<'a> {
    /// A person who looks at what the sweep would do with the worktrees that they may see.
    Preview {
        access: &'a WorktreeAccess,
        progress: Progress<'a>,
        save_unfinished: bool,
    },
    /// The sweep, which trusts what it read in the last day and records what it reads now.
    Sweep {
        start: &'a SweepStart,
        save_unfinished: bool,
    },
}

impl Decider<'_> {
    fn lane(&self) -> GitLane {
        match self {
            Decider::Preview { .. } => GitLane::Interactive,
            Decider::Sweep { .. } => GitLane::Deferred,
        }
    }

    /// Whether unfinished changes may be saved. It stays the same through one pass.
    fn save_unfinished(&self) -> bool {
        match self {
            Decider::Preview {
                save_unfinished, ..
            }
            | Decider::Sweep {
                save_unfinished, ..
            } => *save_unfinished,
        }
    }
}

pub struct RemovalPlan {
    pub rows: Vec<Worktree>,
    pub states: HashMap<String, WorktreeState>,
    pub decisions: Vec<RemovalDecision>,
    pub disks: Vec<Disk>,
}

/// The volume of each folder, and the free bytes of each volume that could be read.
#[derive(Default)]
pub struct Volumes {
    of: HashMap<String, String>,
    pub free: HashMap<String, u64>,
}

impl Volumes {
    pub fn read(disks: &[Disk]) -> Volumes {
        let mut volumes = Volumes::default();
        for disk in disks {
            volumes.free.insert(disk.path.clone(), disk.free);
            for folder in &disk.folders {
                volumes.of.insert(folder.clone(), disk.path.clone());
            }
        }
        volumes
    }

    pub fn volume_of(&self, path: &str) -> String {
        self.of.get(path).cloned().unwrap_or_default()
    }

    /// None when it is unknown.
    pub fn free_at(&self, path: &str) -> Option<u64> {
        self.free.get(&self.volume_of(path)).copied()
    }
}

pub struct LocalProcess {
    pub pid: i32,
    pub name: String,
    pub git_file_watcher: bool,
    resolved_paths: Vec<String>,
}

impl LocalProcess {
    pub fn works_inside(&self, resolved_root: &str) -> bool {
        let mut paths = self.resolved_paths.iter();
        paths.any(|path| path_at_or_below(path, resolved_root))
    }
}

pub async fn local_processes() -> Result<Vec<LocalProcess>> {
    let read = read_process_paths().await.map_err(Error::new)?;
    let mut processes = Vec::from_iter(read.into_iter().map(|process| LocalProcess {
        pid: process.pid,
        name: process.name,
        git_file_watcher: false,
        resolved_paths: process.paths,
    }));
    for process in processes.iter_mut().filter(|process| process.name == "git") {
        let command = read_process_command(process.pid).await.unwrap_or_default();
        process.git_file_watcher = matches!(&command[..], [program, first, ..]
            if base(program) == "git" && first == "fsmonitor--daemon");
    }
    Ok(processes)
}

pub struct Evidence {
    lane: GitLane,
    pub states: HashMap<String, WorktreeState>,
    list_failed: HashMap<String, Error>,
    machine: Result<MachineWork>,
    work: HashMap<String, AttnWork>,
    processes: Result<Vec<LocalProcess>>,
}

fn hold(status: &'static str, why: impl Into<String>) -> WorktreeHold {
    WorktreeHold {
        status,
        why: why.into(),
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

fn state_hold(row: &Worktree, evidence: &Evidence) -> Option<WorktreeHold> {
    if let Some(err) = evidence.list_failed.get(&row.main_repo) {
        let why = format!("its repository could not be listed: {err}");
        return Some(hold(WORKTREE_SWEEP_UNKNOWN, why));
    }
    let Some(state) = evidence.states.get(&row.path) else {
        return Some(hold(WORKTREE_SWEEP_UNKNOWN, "git no longer lists it"));
    };
    let (status, why) = if state.prunable {
        (
            WORKTREE_SWEEP_KEPT_STALE,
            "git still lists it but the directory is gone",
        )
    } else if state.locked {
        (WORKTREE_SWEEP_KEPT_IN_USE, "git reports it locked")
    } else if row.pinned() {
        (WORKTREE_SWEEP_PINNED, "kept forever by you")
    } else if state.detached || state.branch.is_empty() {
        (
            WORKTREE_SWEEP_KEPT_DETACHED,
            "it is on no branch, so nothing could bring it back",
        )
    } else {
        return None;
    };
    Some(hold(status, why))
}

/// Whether to look again at what the list shows. A worktree is first looked at once it is idle, and then once a day.
fn facts_are_old(
    row: &Worktree,
    candidate: &RemovalCandidate,
    now: SystemTime,
    idle: Duration,
) -> bool {
    let first_look = || candidate.last_use.is_some_and(|used| now >= used + idle);
    !row.pinned()
        && match parse_rfc3339(&row.observed_at) {
            Some(at) => now >= at + CONTENTS_RECHECK,
            None => first_look(),
        }
}

/// Why saving the work to local git would not fit on its volume: the snapshot must leave DISK_FREE free, and an unknown
/// volume never takes one.
pub fn unfinished_changes_overflow(work: &ChangedWork, free: Option<u64>) -> Option<String> {
    let (count, s) = (work.files.len(), plural(work.files.len()));
    let bytes = work.bytes().max(0) as u64;
    let Some(free) = free else {
        return Some(format!(
            "{count} unfinished change{s}, and free space on its volume is unknown, so they are not saved"
        ));
    };
    let keeps = DISK_FREE as u64;
    (free < keeps || free - keeps < bytes).then(|| {
        format!(
            "{count} unfinished change{s} ({}) would not fit in local Git above the {} its volume keeps free",
            space_gb(bytes),
            space_gb(keeps)
        )
    })
}

/// How many bytes on disk go with the folder. A file with links from elsewhere stays.
pub async fn reclaimable_bytes(ctx: &CancelCtx, root: &str) -> Result<i64> {
    use std::os::unix::fs::MetadataExt;
    let (ctx, root) = (ctx.clone(), root.to_string());
    files::outside(move |fs| {
        let root = Path::new(&root);
        let mut links: HashMap<(u64, u64), u64> = HashMap::new();
        let mut total = 0;
        disk::walk(fs, root, &mut |entry| {
            if let Some(ended) = ctx.err() {
                return Err(Error::ended(ended));
            }
            if let Some(err) = entry.error {
                return if entry.path == root {
                    Err(err)
                } else {
                    Ok(Walk::On)
                };
            }
            let Ok(info) = disk::lstat(fs, entry.path) else {
                return Ok(Walk::On);
            };
            let bytes = info.blocks() as i64 * 512;
            if info.is_dir() || info.nlink() <= 1 {
                total += bytes;
                return Ok(Walk::On);
            }
            let seen = links.entry((info.dev(), info.ino())).or_default();
            *seen += 1;
            if *seen == info.nlink() {
                total += bytes;
            }
            Ok(Walk::On)
        })?;
        Ok(total)
    })
    .await
}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::answer_worktree_removal_preview,
        Beside,
        own_view(),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.socket_conn(
        Daemon::serve_worktree_removal_preview,
        own_view(),
        Recovery::Served,
    );
}

/// For a command that shows a caller what its own profile may see.
pub fn own_view<M: Sync + 'static>() -> Scope<Daemon, M> {
    within_profile(|_: &Daemon, _, _: &M| Box::pin(async { Ok(()) }))
}

/// Whether the hold decides without a look at the contents. A worktree is looked at before the sweep first says that it is
/// about to go, and again once it has unfinished changes.
fn settled(row: &Worktree, hold: &WorktreeHold) -> bool {
    hold.status != WORKTREE_SWEEP_LEAVING || (row.sweep_status == hold.status && !row.dirty)
}

fn ended(ctx: &CancelCtx) -> Result<()> {
    ctx.err().map_or(Ok(()), |err| Err(Error::ended(err)))
}

#[methods]
impl Daemon {
    async fn answer_worktree_removal_preview(
        self: Arc<Self>,
        from: From<Self>,
        m: WorktreeRemovalPreviewMessage,
    ) {
        let (ctx, connected) = self.life.ctx().with_cancel();
        let access = WorktreeAccess::of(&ctx, &from.profile);
        let progress = |progress| {
            let progress = WorktreeRemovalPreviewProgressEvent {
                request_id: m.request_id.clone(),
                progress,
                ..WorktreeRemovalPreviewProgressEvent::new()
            };
            self.send_to_client(&from.client, &progress);
        };
        let preview = self.preview_worktree_removals(&ctx, self.clock.wall(), &access, &progress);
        tokio::pin!(preview);
        let previewed = tokio::select! {
            biased;
            previewed = &mut preview => previewed,
            () = from.client.written.cancelled() => {
                connected.cancel();
                preview.await
            }
        };
        let mut result = WorktreeRemovalPreviewResultEvent {
            request_id: m.request_id.clone(),
            success: previewed.is_ok(),
            ..WorktreeRemovalPreviewResultEvent::new()
        };
        match previewed {
            Ok(preview) => result.worktree_removal_preview = Some(preview),
            Err(err) => result.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &result);
    }

    async fn serve_worktree_removal_preview(
        self: Arc<Self>,
        from: SocketCaller,
        _: WorktreeRemovalPreviewMessage,
        mut conn: Conn,
    ) {
        let (ctx, connected) = self.life.ctx().with_cancel();
        let access = WorktreeAccess::of(&ctx, &self.profile_of_caller(&from).await);
        let (told, mut steps) = mpsc::unbounded_channel();
        let progress = move |step| {
            let _ = told.send(Response {
                ok: true,
                worktree_removal_preview_progress: Some(step),
                ..Response::default()
            });
        };
        let preview = self.preview_worktree_removals(&ctx, self.clock.wall(), &access, &progress);
        tokio::pin!(preview);
        let mut listening = true;
        let previewed = loop {
            tokio::select! {
                biased;
                Some(step) = steps.recv() => {
                    let _ = conn.send(&step).await;
                }
                previewed = &mut preview => break previewed,
                () = conn.hung_up(), if listening => {
                    listening = false;
                    connected.cancel();
                }
            }
        };
        while let Ok(step) = steps.try_recv() {
            let _ = conn.send(&step).await;
        }
        let answer = match previewed {
            Ok(preview) => Response {
                ok: true,
                worktree_removal_preview: Some(preview),
                ..Response::default()
            },
            Err(err) => Response {
                error: Some(err.to_string()),
                ..Response::default()
            },
        };
        let _ = conn.send(&answer).await;
    }

    pub async fn preview_worktree_removals(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        now: SystemTime,
        access: &WorktreeAccess,
        progress: Progress<'_>,
    ) -> Result<WorktreeRemovalPreview> {
        let decider = Decider::Preview {
            access,
            progress,
            save_unfinished: self.sweep_saves_unfinished_changes(),
        };
        let plan = self.decide_worktree_removals(ctx, now, &decider).await?;
        let days = |of: Duration| (of.as_secs() / (24 * 60 * 60)) as i64;
        let decisions = plan.decisions.into_iter().zip(&plan.rows);
        let decisions = decisions.map(|(decision, row)| WorktreeRemovalDecision {
            action: WorktreeRemovalAction::from_wire(decision.action.as_str()),
            branch: Some(live_branch_of(row, &plan.states)),
            eligible_at: decision.eligible_at.map(rfc3339),
            last_use_at: decision.last_use.map(rfc3339),
            main_repo: row.main_repo.clone(),
            path: decision.path,
            reasons: decision.reasons,
            reclaimable_bytes: decision.reclaimable,
        });
        let volumes = plan.disks.into_iter().map(|disk| WorktreeRemovalVolume {
            free_bytes: disk.free as i64,
            path: disk.path,
        });
        Ok(WorktreeRemovalPreview {
            decisions: decisions.collect(),
            idle_days: days(self.worktree_sweep_idle()),
            low_space_bytes: LOW_SPACE as i64,
            recent_floor_days: days(RECENT_USE_FLOOR),
            volumes: volumes.collect(),
        })
    }

    pub async fn decide_worktree_removals(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        now: SystemTime,
        decider: &Decider<'_>,
    ) -> Result<RemovalPlan> {
        let mut rows = self.store.worktrees().await;
        let asker = match decider {
            Decider::Preview { access, .. } if !access.profile.is_empty() => Some(*access),
            _ => None,
        };
        if let Some(access) = asker {
            let mut allowed = Vec::new();
            for row in rows {
                if access.allows(self, "", &row.path).await {
                    allowed.push(row);
                }
            }
            rows = allowed;
        }
        let mut evidence = self
            .read_worktree_evidence(ctx, &rows, decider.lane())
            .await;
        if let (Some(access), Ok(machine)) = (asker, &mut evidence.machine) {
            let mut own = Vec::new();
            for session in std::mem::take(&mut machine.live) {
                if self.session_profile_owner(&session.id).await == access.profile {
                    own.push(session);
                }
            }
            machine.live = own;
        }
        let roots: Vec<String> = rows.iter().map(|row| row.path.clone()).collect();
        let vitals = self.machine_vitals(ctx, &roots).await;
        let disks = vitals.map(|vitals| vitals.disks).unwrap_or_default();
        let volumes = Volumes::read(&disks);

        let mut candidates = Vec::with_capacity(rows.len());
        for row in &rows {
            ended(ctx)?;
            let mut candidate = evidence.of(ctx, self, row, now, None).await;
            candidate.volume = volumes.volume_of(&row.path);
            candidates.push(candidate);
        }
        let idle = self.worktree_sweep_idle();
        let reading = candidates.iter().enumerate();
        let reading = reading.filter(|(_, candidate)| may_go(candidate, &volumes.free, now, idle));
        let reading: Vec<usize> = reading.map(|(i, _)| i).collect();
        if let Decider::Sweep { start, .. } = decider {
            let save = decider.save_unfinished();
            let decides = |i: usize| {
                start.asks_what_is_merged()
                    && reading.contains(&i)
                    && kept_for_contents(&rows[i], candidates[i].last_use, now, save).is_none()
            };
            let looked = (0..rows.len())
                .filter(|i| decides(*i) || facts_are_old(&rows[*i], &candidates[*i], now, idle));
            let looked: Vec<usize> = looked.collect();
            let refreshed = looked.iter().map(|i| rows[*i].clone()).collect();
            self.refresh_merge_facts(ctx, refreshed, &evidence.states, now)
                .await?;
            for i in looked {
                if let Some(seen) = self.store.worktree(&rows[i].path).await {
                    rows[i] = seen;
                }
            }
        }
        for (done, i) in reading.iter().enumerate() {
            ended(ctx)?;
            let (row, candidate) = (&rows[*i], &mut candidates[*i]);
            match decider {
                Decider::Sweep { start, .. } => {
                    let save = decider.save_unfinished();
                    let known =
                        kept_for_contents(row, candidate.last_use, now, save).or_else(|| {
                            start
                                .hold(merged(row))
                                .filter(|hold| settled(row, hold))
                                .cloned()
                        });
                    if let Some(known) = known {
                        candidate.holds.push(known);
                        continue;
                    }
                }
                Decider::Preview { progress, .. } => progress(WorktreeRemovalPreviewProgress {
                    done: done as i64,
                    path: row.path.clone(),
                    total: reading.len() as i64,
                }),
            }
            let free = volumes.free.get(&candidate.volume).copied();
            let held = self.held_by_contents(ctx, row, free, decider).await;
            if matches!(decider, Decider::Sweep { .. })
                && let Some(held) = held.clone().filter(|held| held_for_contents(held.status))
            {
                self.record_sweep_verdict(row, kept_verdict(held, now))
                    .await;
            }
            candidate.holds.extend(held);
            pausepoint::at(WORKTREE_CONTENTS_READ).await;
        }
        let decisions = plan_worktree_removals(&candidates, volumes.free, now, idle).await;
        Ok(RemovalPlan {
            rows,
            states: evidence.states,
            decisions,
            disks,
        })
    }

    /// Whether the worktree is idle for long enough and nothing in it or around it keeps it.
    pub async fn may_go_now(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        row: &Worktree,
        decider: &Decider<'_>,
    ) -> bool {
        let now = self.clock.wall();
        let evidence = self
            .read_worktree_evidence(ctx, std::slice::from_ref(row), decider.lane())
            .await;
        let mut candidate = evidence.of(ctx, self, row, now, None).await;
        let vitals = self
            .machine_vitals(ctx, std::slice::from_ref(&row.path))
            .await;
        let disks = vitals.map(|vitals| vitals.disks).unwrap_or_default();
        let volumes = Volumes::read(&disks);
        candidate.volume = volumes.volume_of(&row.path);
        let idle = self.worktree_sweep_idle();
        may_go(&candidate, &volumes.free, now, idle)
            && self
                .held_by_contents(ctx, row, volumes.free_at(&row.path), decider)
                .await
                .is_none()
    }

    pub async fn read_worktree_evidence(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        rows: &[Worktree],
        lane: GitLane,
    ) -> Evidence {
        let mut processes = local_processes().await;
        if let Ok(processes) = &mut processes {
            processes.retain(|process| !process.git_file_watcher);
        }
        let machine = self.work_on_this_machine(ctx).await;
        let mut listed: HashMap<&str, Option<Error>> = HashMap::new();
        let mut states = HashMap::new();
        for row in rows {
            if listed.contains_key(&row.main_repo[..]) {
                continue;
            }
            let read = self.list_worktree_states(ctx, lane, &row.main_repo).await;
            let failed = match read {
                Ok(read) => {
                    states.extend(read.into_iter().map(|state| (state.path.clone(), state)));
                    None
                }
                Err(err) => Some(err),
            };
            listed.insert(&row.main_repo, failed);
        }
        let failed = listed.into_iter();
        let failed = failed.filter_map(|(repo, failed)| Some((repo.to_string(), failed?)));
        let work = match &machine {
            Ok(machine) => machine.in_worktrees(rows, &states).await,
            Err(_) => HashMap::new(),
        };
        Evidence {
            lane,
            list_failed: failed.collect(),
            states,
            machine,
            work,
            processes,
        }
    }

    async fn unsettled_save_at(&self, row: &Worktree) -> Option<String> {
        let saves = match self.saved_checkouts_at(&row.main_repo, &row.path).await {
            Ok(saves) => saves,
            Err(err) => return Some(format!("what attn saved of it could not be read: {err}")),
        };
        saves.iter().find_map(|save| {
            if self.repositories.checkouts.holds_leftover(&save.generation) {
                return Some("attn is still settling what the last daemon left of it".into());
            }
            (save.phase == SAVED_CHECKOUT_RESTORING)
                .then(|| "putting it back stopped partway, so it is yours to delete".into())
        })
    }

    /// What git records of the use of a worktree: the latest of its dates, and what keeps it.
    async fn read_git_evidence(
        &self,
        ctx: &CancelCtx,
        lane: GitLane,
        path: &str,
        busy: bool,
        now: SystemTime,
    ) -> (Option<SystemTime>, Vec<WorktreeHold>) {
        let git = &self.repositories.git;
        let read = git.run(ctx, observing(lane), |ctx, client| async move {
            let setup = client.read_worktree_setup(&ctx, path).await?;
            let committed = client.last_commit_time(&ctx, path).await?;
            Ok((setup, committed))
        });
        let (setup, committed) = match read.await {
            Ok(read) => read,
            Err(err) => {
                let why = format!("what git records for it could not be read: {err}");
                return (None, vec![hold(WORKTREE_SWEEP_UNKNOWN, why)]);
            }
        };
        let used = setup.added_at.max(setup.git_used).max(Some(committed));
        let mut holds = Vec::new();
        if !setup.underway.is_empty() {
            let why = format!("git has {} under way in it", setup.underway.join(", "));
            holds.push(hold(WORKTREE_SWEEP_KEPT_IN_USE, why));
        }
        for (lock, since) in &setup.locks {
            let why = match busy {
                true => format!("git holds {lock} in it"),
                false => format!(
                    "a stale git lock, {lock}, left {} ago with no process inside; delete it to let the worktree go",
                    idle_days(now, *since)
                ),
            };
            holds.push(hold(WORKTREE_SWEEP_KEPT_IN_USE, why));
        }
        (used, holds)
    }

    /// Why what the worktree holds keeps it, or None when all of it can be saved or made again.
    async fn held_by_contents(
        &self,
        ctx: &CancelCtx,
        row: &Worktree,
        free: Option<u64>,
        decider: &Decider<'_>,
    ) -> Option<WorktreeHold> {
        let unknown = |why: String| Some(hold(WORKTREE_SWEEP_UNKNOWN, why));
        let (lane, save_unfinished) = (decider.lane(), decider.save_unfinished());
        let (git, path) = (&self.repositories.git, &row.path);
        let read = git.run(ctx, observing(lane), |ctx, client| async move {
            let mut unsaved: Unsaved = client.unsaved_files(&ctx, path).await?;
            let mut work = ChangedWork::default();
            if unsaved.changed > 0 && save_unfinished {
                work = client.changed_work(&ctx, path).await?;
                unsaved.ignored = client.ignored_entries(&ctx, path).await?;
            }
            let tip = client.head_commit(&ctx, path).await?;
            Ok((unsaved, work, tip))
        });
        let (unsaved, work, tip) = match read.await {
            Ok(read) => read,
            Err(err) => return unknown(format!("what it holds could not be read: {err}")),
        };
        if unsaved.changed > 0 {
            let why = match save_unfinished {
                true => unfinished_changes_overflow(&work, free),
                false => Some(format!(
                    "{} unfinished change{}",
                    unsaved.changed,
                    plural(unsaved.changed)
                )),
            };
            if let Some(why) = why {
                return Some(hold(WORKTREE_SWEEP_KEPT_DIRTY, why));
            }
        }
        let private = git.run(ctx, observing(lane), |ctx, client| async move {
            client.check_private_state(&ctx, path).await
        });
        if let Err(err) = private.await {
            return match err.cause() {
                Cause::Refused(_) => Some(hold(WORKTREE_SWEEP_KEPT_UNSAVEABLE, err.to_string())),
                _ => unknown(format!("what it holds could not be read: {err}")),
            };
        }
        let plugins = self.setup_plugins_of(row);
        let setup = match self.capture_worktree_setup(ctx, row, &plugins, &tip).await {
            Ok(setup) => setup,
            Err(RemovalFailure::Kept(KeptCheckout { why, .. })) => {
                return Some(hold(WORKTREE_SWEEP_KEPT_UNSAVEABLE, why));
            }
            Err(failed) => return unknown(failed.to_string()),
        };
        let rebuildable = match self.rebuildable_paths(ctx, lane, &row.main_repo).await {
            Ok(rebuildable) => rebuildable,
            Err(err) => return unknown(err.to_string()),
        };
        let lost = self.unrecoverable_in(
            ctx,
            lane,
            row,
            unsaved.ignored.kept,
            super::worktree_saved::vouched_entries(&setup),
            &rebuildable,
        );
        match lost.await {
            Err(err) => unknown(err.to_string()),
            Ok(why) => why.map(|why| hold(WORKTREE_SWEEP_KEPT_UNSAVEABLE, why)),
        }
    }
}

impl Evidence {
    pub async fn of(
        &self,
        ctx: &CancelCtx,
        d: &Daemon,
        row: &Worktree,
        now: SystemTime,
        ignore: Option<&CheckoutLease>,
    ) -> RemovalCandidate {
        let root = normalized(&row.path).await;
        let mut holds = Vec::from_iter(state_hold(row, self));
        let mut last_use = None;
        if let Ok(machine) = &self.machine {
            let (live, seen) = machine.live_in(&root);
            if !live.is_empty() {
                let why = format!("{} is running in it", live.join(", "));
                holds.push(hold(WORKTREE_SWEEP_KEPT_LIVE_SESSION, why));
                last_use = seen;
            }
        }
        let key = CheckoutKey::of(&row.path, &row.main_repo, &row.branch);
        if let Some(claim) = d.repositories.checkouts.covering(key, ignore).await {
            holds.push(hold(WORKTREE_SWEEP_KEPT_IN_USE, claim));
        }
        if let Some(unsettled) = d.unsettled_save_at(row).await {
            holds.push(hold(WORKTREE_SWEEP_UNKNOWN, unsettled));
        }
        let work = self.work.get(&row.path).copied().unwrap_or_default();
        match &self.machine {
            Err(err) => {
                let why = format!("whether attn worked in it is unknown: {err}");
                holds.push(hold(WORKTREE_SWEEP_UNKNOWN, why));
            }
            Ok(_) if row.origin == "git" && !work.worked => {
                holds.push(hold(
                    WORKTREE_SWEEP_KEPT_OUTSIDE_ATTN,
                    ADDED_OUTSIDE_ATTN_REASON,
                ));
            }
            Ok(_) => last_use = last_use.max(work.last_use),
        }
        let mut busy = false;
        match &self.processes {
            Err(err) => {
                busy = true;
                let why = format!("the processes working in it could not be read: {err}");
                holds.push(hold(WORKTREE_SWEEP_UNKNOWN, why));
            }
            Ok(processes) => {
                for process in processes.iter().filter(|of| of.works_inside(&root)) {
                    busy = true;
                    let why = format!("{} (pid {}) works inside it", process.name, process.pid);
                    holds.push(hold(WORKTREE_SWEEP_KEPT_IN_USE, why));
                }
            }
        }
        if self
            .states
            .get(&row.path)
            .is_some_and(|state| !state.prunable)
        {
            let read = d.read_git_evidence(ctx, self.lane, &row.path, busy, now);
            let (used, held) = read.await;
            last_use = last_use.max(used);
            holds.extend(held);
        }
        let (ctx, path) = (ctx.clone(), row.path.clone());
        RemovalCandidate {
            path: row.path.clone(),
            volume: String::new(),
            last_use,
            holds,
            measure: Box::new(move || {
                let (ctx, path) = (ctx.clone(), path.clone());
                Box::pin(async move { reclaimable_bytes(&ctx, &path).await })
            }),
        }
    }
}
