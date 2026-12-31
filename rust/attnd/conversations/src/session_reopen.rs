pub(crate) mod runtime;

use std::sync::Arc;
use std::time::Duration;

use attn_adapters::plugin::registration::{AFTER_CREATE, BEFORE_CREATE};
use attn_garden::garden::Execution;
use attn_git::checkout::{Admission, LocalPath, Verdict};
use attn_git::checkout_coordinator::{CheckoutKey, CheckoutLease, canonical, checkout_mutation};
use attn_git::git::{Client, generate_worktree_path, repository_top};
use attn_git::git_executor::{GitTask, GitTaskKind};
use attn_git::worktree_maintenance::{CleanupProtection, ForegroundProtection};
use attn_git::{Error, Result};
use attn_harness::harness::{Availability, ConversationRef, DirMissing, Kind};
use attn_protocol::{
    Command, ProfileID, ReopenInspectMessage, ReopenInspection, ReopenTarget,
    ReopenWorktreeMessage, ReopenWorktreeResult, SavedPath, SessionID, SessionLedgerEntry,
    SessionReopen, SessionReopenAction,
};
use attn_rt::golang::{duration_string, filepath, quote};
use attn_rt::{CancelCtx, files};
use attn_store::SavedCheckout;

use crate::prelude::*;
use attnd_base::conversations::session_reopen::{NoReturn, WorktreeReturn};
use attnd_base::garden::continuations::NoAnswer;
use attnd_base::plugins::worktree::{AfterCreate, BeforeCreate, changed_sources};
use attnd_base::repositories::error_of;
use attnd_base::repositories::worktree_saved::SavedReturn;
use attnd_base::repositories::worktree_surface::normalized;
use attnd_macros::methods;
use attnd_state::conversations::session_reopen::{BranchInspection, BranchState};
use attnd_state::daemon::Daemon;
use attnd_state::daemon::shared_call::SharedCalls;

pub const DIRECTORY_PRESENT: &str = "present";

pub const DIRECTORY_MISSING: &str = "missing";

pub const DIRECTORY_UNAVAILABLE: &str = "unavailable";

pub const DIRECTORY_UNKNOWN: &str = "unknown";

const GONE: &str = "its directory no longer exists";

const NOT_OURS: &str =
    "its directory no longer exists, and it was not a worktree attn can put back";

/// Ends a return that an outpost stopped answering, so that callers that wait for it fail and can try again. On a laptop
/// that also ran a test suite, restoring a saved checkout of 100,000 files took 27 s, and recreating it with git worktree
/// add 35 s.
const OUTPOST_WORKTREE_RETURN_TRIPWIRE: Duration = Duration::from_mins(15);

const OUTPOST_WORKTREE_RETURN_TIMER: &str = "outpost-worktree-return";

#[methods]
impl BranchState {
    fn as_str(self) -> &'static str {
        match self {
            BranchState::Local => "local",
            BranchState::RemoteOnly => "remote_only",
            BranchState::Gone => "gone",
            BranchState::Merged => "merged",
        }
    }
}

/// Whether a closed session can open again, and what that takes.
#[derive(Debug, Clone, Default)]
pub struct SessionReopenVerdict {
    pub session_id: SessionID,
    pub kind: attn_protocol::SessionKind,
    pub execution: Execution,
    /// The conversation to resume, or "".
    pub resume: String,
    pub live: bool,
    pub reopenable: bool,
    pub reason: String,
    pub warning: String,
    pub actions: Vec<SessionReopenAction>,
    pub directory_state: String,
    pub branch_state: String,
    pub profile_id: ProfileID,
    pub profile_deleted: bool,
    pub recreate_path: String,
    pub inspection: BranchInspection,
    pub branch_merged: bool,
    pub directory: Verdict,
    pub saved: Option<Box<SavedCheckout>>,
    /// What attn does with the worktree now, for which the reopen has to wait.
    pub pending: String,
    pub conversation_gone: bool,
}

fn text(value: &Option<String>) -> &str {
    value.as_deref().unwrap_or_default()
}

fn said(value: &str) -> Option<String> {
    Some(value.to_string()).filter(|value| !value.is_empty())
}

impl SessionReopenVerdict {
    pub fn offers(&self, action: &SessionReopenAction) -> bool {
        self.actions.contains(action)
    }

    pub fn wire(&self) -> SessionReopen {
        SessionReopen {
            reopenable: self.reopenable,
            actions: self.actions.clone(),
            directory_state: self.directory_state.clone(),
            profile_id: self.profile_id.clone(),
            profile_deleted: self.profile_deleted,
            reason: said(&self.reason),
            warning: said(&self.warning),
            branch_state: said(&self.branch_state),
            conversation_gone: self.conversation_gone.then_some(true),
        }
    }

    pub fn apply_inspection(&mut self, inspected: ReopenInspection) {
        let machine = inspected.verdict;
        self.reopenable = machine.reopenable;
        self.actions = machine.actions;
        self.directory_state = machine.directory_state;
        self.branch_state = machine.branch_state.unwrap_or_default();
        self.reason = machine.reason.unwrap_or_default();
        self.warning = machine.warning.unwrap_or_default();
        self.recreate_path = inspected.recreate_path;
        self.conversation_gone = inspected.conversation_gone;
        self.inspection = BranchInspection {
            remote: inspected.remote,
            stale_registration: inspected.stale_registration,
            ..BranchInspection::default()
        };
    }

    pub fn machine_target(&self) -> ReopenTarget {
        let of = &self.execution;
        ReopenTarget {
            session_id: self.session_id.clone(),
            conversation: self.resume.clone(),
            cwd: of.cwd.clone(),
            agent: of.agent.clone(),
            kind: self.kind.clone(),
            branch: of.branch.clone(),
            repository: of.repository_root.as_unverified_str().to_string(),
            repository_subdir: of.repository_subdir.clone(),
        }
    }

    pub fn offer(&mut self, action: SessionReopenAction) {
        self.actions = vec![action];
    }

    pub fn can_reopen(&mut self, warning: String) {
        self.reopenable = true;
        self.warning = warning;
        self.offer(SessionReopenAction::Reopen);
    }
}

struct ReopenWorktreePlan {
    repository: String,
    branch: String,
    starting_from: String,
    path: String,
    /// The branch is only on a remote.
    fetched: bool,
}

pub fn subdir_within(root: &str, cwd: &str) -> String {
    let relative = filepath::rel(root, cwd).ok();
    relative.filter(|below| below != ".").unwrap_or_default()
}

async fn inside_a_checkout(dir: String) -> bool {
    files::outside(move |fs| !repository_top(fs, &dir).is_empty()).await
}

/// The checkout of another branch that git has registered at the folder, though it is gone.
pub async fn other_head_registered_at(inspected: &BranchInspection, root: &str) -> Option<String> {
    for registered in &inspected.missing_elsewhere {
        if normalized(&registered.path).await != root {
            continue;
        }
        return Some(match registered.branch.as_str() {
            "" => "a detached HEAD".into(),
            branch => format!("branch {branch}"),
        });
    }
    None
}

/// Where the session starts in the worktree that is back. `root_allowed` when the root will do.
pub async fn reopen_directory_inside_worktree(
    worktree: &str,
    execution: &Execution,
    root_allowed: bool,
) -> Result<String> {
    let subdir = execution.repository_subdir.trim();
    if ["", "."].contains(&subdir) {
        return Ok(worktree.into());
    }
    let candidate = canonical(&format!("{worktree}/{subdir}")).await;
    if Verdict::local(&LocalPath::here(&candidate)).await.present() {
        return Ok(candidate);
    }
    match root_allowed {
        true => Ok(worktree.into()),
        false => Err(Error::new(format!(
            "the worktree is back at {worktree}, but it has no {subdir} to start in"
        ))),
    }
}

fn reopen_worktree_plan(
    verdict: &SessionReopenVerdict,
    action: &SessionReopenAction,
) -> Result<ReopenWorktreePlan> {
    let branch = verdict.execution.branch.trim();
    let remote = &verdict.inspection.remote;
    let (starting_from, fetched) = match action {
        SessionReopenAction::Reopen | SessionReopenAction::RecreateWorktreeAndReopen => {
            (branch.into(), false)
        }
        SessionReopenAction::FetchRecreateAndReopen if remote.is_empty() => {
            let why = format!("no remote carries branch {branch} any more");
            return Err(Error::new(why));
        }
        SessionReopenAction::FetchRecreateAndReopen => (format!("{remote}/{branch}"), true),
        SessionReopenAction::Unrecognized(other) => {
            let why = format!("{} does not recreate a worktree", quote(other));
            return Err(Error::new(why));
        }
    };
    Ok(ReopenWorktreePlan {
        repository: LocalPath::saved_here(
            &verdict.execution.repository_root.trimmed(),
            "reopen runs on the session's machine",
        )
        .into_string(),
        branch: branch.into(),
        starting_from,
        path: verdict.recreate_path.clone(),
        fetched,
    })
}

/// Checks the branch out at the path, and answers with the local branch.
async fn add_reopened_worktree(
    ctx: &CancelCtx,
    client: &Client,
    plan: &ReopenWorktreePlan,
    stale_registration: bool,
) -> Result<String> {
    let repository = &plan.repository;
    if stale_registration {
        let registered = client.observe_worktrees(ctx, repository).await;
        let registered =
            registered.map_err(|err| err.within(&format!("read worktrees of {repository}")))?;
        for stale in registered {
            if !stale.prunable || stale.branch.trim() != plan.branch {
                continue;
            }
            let path = &stale.path;
            let forgotten = client.forget_missing_worktree(ctx, repository, path).await;
            forgotten.map_err(|err| {
                err.within(&format!("clear the stale registration of worktree {path}"))
            })?;
        }
    }
    let (from, path) = (&plan.starting_from, &plan.path);
    if plan.fetched {
        return client
            .create_worktree_from_remote_branch(ctx, repository, from, path, "")
            .await;
    }
    client
        .create_worktree_from_branch(ctx, repository, from, path, "")
        .await?;
    Ok(plan.branch.clone())
}

#[methods]
impl Daemon {
    pub async fn reopen_execution_from_ledger(&self, entry: &SessionLedgerEntry) -> Execution {
        let mut execution = self
            .garden_dispatch(entry.id.as_str())
            .await
            .unwrap_or_default();
        execution.session_id = entry.id.clone();
        if execution.cwd.is_empty() {
            execution.cwd = entry.directory.clone();
        }
        if execution.repository_root.is_empty() {
            execution.repository_root = SavedPath::new(text(&entry.main_repo));
        }
        for (at, known) in [
            (&mut execution.agent, entry.agent.as_str()),
            (&mut execution.branch, text(&entry.branch)),
        ] {
            if at.is_empty() {
                *at = known.into();
            }
        }
        execution
    }

    pub async fn plan_reopen_profile(&self, verdict: &mut SessionReopenVerdict) {
        let id = &verdict.session_id;
        let profile = self.store.session_profile_id(id.as_str()).await;
        verdict.profile_id = profile.unwrap_or_else(|err| {
            self.logf(&format!(
                "reopen: reading the profile of session {id}: {err}"
            ));
            ProfileID::default()
        });
        verdict.profile_deleted = verdict.profile_id.is_empty()
            || self
                .store
                .live_profile(verdict.profile_id.as_str())
                .await
                .is_err();
    }

    pub async fn decide_reopen_place(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        verdict: &mut SessionReopenVerdict,
        has_launch_intent: bool,
    ) -> Result<()> {
        let missing = DirMissing::from_verdict(&verdict.directory);
        let conversation = self
            .reopen_conversation(verdict, missing, has_launch_intent)
            .await;
        match verdict.directory_state.as_str() {
            DIRECTORY_PRESENT => match conversation {
                Ok(()) => {
                    verdict.reopenable = true;
                    verdict.offer(SessionReopenAction::Reopen);
                }
                Err(why) => verdict.reason = why,
            },
            DIRECTORY_MISSING => {
                return self
                    .decide_missing_directory(ctx, verdict, conversation)
                    .await;
            }
            DIRECTORY_UNKNOWN => {
                let id = &verdict.session_id;
                verdict.reason = format!("session {id} saved no directory to reopen in");
            }
            _ if verdict.reason.is_empty() => {
                verdict.reason = "its directory cannot be opened".into();
            }
            _ => {}
        }
        Ok(())
    }

    async fn decide_missing_directory(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        verdict: &mut SessionReopenVerdict,
        conversation: std::result::Result<(), String>,
    ) -> Result<()> {
        let repo = LocalPath::saved_here(
            &verdict.execution.repository_root.trimmed(),
            "decide_missing_directory runs on the session's machine",
        );
        let branch = &verdict.execution.branch.trim().to_string();
        if repo.is_empty() || branch.is_empty() {
            verdict.reason = NOT_OURS.into();
            return Ok(());
        }
        let inspecting = format!("inspect branch {branch} in {repo}");
        let inspected = self.branch_availability(ctx, repo.as_str(), branch).await;
        let inspected = inspected.map_err(|err| err.within(&inspecting))?;
        verdict.inspection = inspected.clone();
        if inspected.repo_missing {
            verdict.reason = format!("{GONE}, and its repository is gone too");
            return Ok(());
        }
        verdict.branch_state = inspected.state.as_str().into();
        let mut candidates = inspected.registered.clone();
        let rows = self
            .store
            .across_profiles("saved checkouts by repo and branch during reopen inspection")
            .saved_checkouts_for(repo.as_str(), "", branch)
            .await;
        let rows =
            rows.map_err(|err| Error::new(format!("read saved checkouts of {branch}: {err}")))?;
        candidates.extend(rows.into_iter().map(|row| row.path));
        let Some(target) = self.worktree_root_of(&verdict.execution, candidates).await else {
            verdict.reason = NOT_OURS.into();
            return Ok(());
        };
        verdict.recreate_path = target.clone();
        verdict.execution.repository_subdir =
            subdir_within(&target, verdict.execution.cwd.as_unverified_str());
        let there = Verdict::local(&LocalPath::here(&target)).await;
        verdict.reason = if let Some(err) = there.error() {
            format!("{GONE}, and {target} cannot be checked: {err}")
        } else if !there.missing() {
            format!(
                "{GONE}, but {target} is still there, so attn will not put the worktree back over it"
            )
        } else if let Err(why) = conversation {
            format!("{why}, and {GONE}")
        } else if inspected.already_checked_out {
            format!("{GONE}, and branch {branch} is checked out somewhere else already")
        } else if let Some(head) = other_head_registered_at(&inspected, &target).await {
            format!(
                "{GONE}, but git still has a worktree on {head} registered at {target}, not on branch {branch}, so attn will not replace it"
            )
        } else {
            return self
                .decide_free_place(ctx, verdict, repo.as_str(), &target, branch)
                .await;
        };
        Ok(())
    }

    /// For a conversation that is there and a path that nothing is in the way of.
    async fn decide_free_place(
        &self,
        ctx: &CancelCtx,
        verdict: &mut SessionReopenVerdict,
        repo: &str,
        target: &str,
        branch: &str,
    ) -> Result<()> {
        if self
            .decide_saved_return(ctx, verdict, repo, target, branch)
            .await?
        {
            return Ok(());
        }
        match verdict.inspection.state {
            BranchState::Local => {
                let subdir = verdict.execution.repository_subdir.clone();
                let holds = self
                    .branch_holds_directory(ctx, repo, branch, &subdir)
                    .await;
                if holds.map_err(|err| err.within(&format!("inspect branch {branch} in {repo}")))? {
                    verdict.can_reopen(format!(
                        "{GONE}; reopening puts the worktree back from branch {branch}"
                    ));
                    return Ok(());
                }
                verdict.reason = format!(
                    "{GONE}; branch {branch} is still here but has no {subdir}, so the worktree can be put back and the session starts at its root"
                );
                verdict.offer(SessionReopenAction::RecreateWorktreeAndReopen);
            }
            BranchState::RemoteOnly => {
                let remote = &verdict.inspection.remote;
                verdict.reason = format!(
                    "{GONE}; branch {branch} is only on {remote}, so it has to be fetched first"
                );
                verdict.offer(SessionReopenAction::FetchRecreateAndReopen);
            }
            BranchState::Gone | BranchState::Merged => {
                let (state, how) = match verdict.branch_merged {
                    true => (BranchState::Merged, "was merged and is"),
                    false => (BranchState::Gone, "is"),
                };
                verdict.branch_state = state.as_str().into();
                verdict.reason = format!(
                    "{GONE}; branch {branch} {how} gone from this repository and its remotes"
                );
            }
        }
        Ok(())
    }

    /// Whether what attn saved of the worktree settles the verdict.
    async fn decide_saved_return(
        &self,
        ctx: &CancelCtx,
        verdict: &mut SessionReopenVerdict,
        repo: &str,
        root: &str,
        branch: &str,
    ) -> Result<bool> {
        let back = self.saved_return_for(repo, root, branch).await;
        let back = back.map_err(|err| err.within(&format!("read saved checkouts of {root}")))?;
        let row = match back {
            SavedReturn::Nothing => return Ok(false),
            SavedReturn::Refused(why) => {
                verdict.reason = format!("{GONE}; {why}");
                return Ok(true);
            }
            SavedReturn::Pending(why) => {
                verdict.can_reopen(format!("{GONE}; {why}"));
                verdict.pending = why;
                return Ok(true);
            }
            SavedReturn::Saved(row) => row,
        };
        let moved = self.check_saved_tip(ctx, &row).await;
        let moved =
            moved.map_err(|err| err.within(&format!("inspect branch {branch} in {repo}")))?;
        if let Some(moved) = moved {
            verdict.reason = format!("{GONE}; {moved}");
            return Ok(true);
        }
        let mut warning = vec![
            GONE.into(),
            "reopening puts back the checkout attn saved there".into(),
        ];
        warning.extend(changed_sources(&row).await);
        verdict.can_reopen(warning.join("; "));
        verdict.saved = Some(row);
        Ok(true)
    }

    /// The root of the worktree that the session ran in, on this machine.
    async fn worktree_root_of(
        &self,
        execution: &Execution,
        mut candidates: Vec<String>,
    ) -> Option<String> {
        if !execution.repository_subdir.trim().is_empty() {
            return self.saved_worktree_root(execution).await;
        }
        let here = "only the machine of the session looks for its worktree";
        let cwd = normalized(LocalPath::saved_here(&execution.cwd, here).as_str()).await;
        let repository =
            normalized(LocalPath::saved_here(&execution.repository_root, here).as_str()).await;
        if cwd.is_empty() || repository.is_empty() {
            return None;
        }
        let branch = execution.branch.trim();
        let listed = self.store.worktrees_of_repo(&repository).await.into_iter();
        let listed = listed.filter(|row| row.branch == branch);
        candidates.extend(listed.map(|row| row.path));
        candidates.push(generate_worktree_path(&repository, branch));
        for candidate in candidates {
            let root = normalized(&candidate).await;
            if root.is_empty() || root == repository {
                continue;
            }
            let below = cwd.strip_prefix(&root);
            if below.is_some_and(|below| below.is_empty() || below.starts_with('/')) {
                return Some(root);
            }
        }
        let parent = filepath::dir(&cwd);
        let free = Verdict::local(&LocalPath::here(&parent)).await.present()
            && !inside_a_checkout(parent).await;
        free.then_some(cwd)
    }

    pub async fn branch_merged(&self, session: &str, branch: &str) -> bool {
        if branch.is_empty() {
            return false;
        }
        let records = self.store.session_pull_requests(session).await;
        records.iter().any(|record| {
            let status = &record.status;
            status.head_branch.trim() == branch && status.state.eq_ignore_ascii_case("merged")
        })
    }

    /// Whether the conversation can go on, and why not.
    pub async fn reopen_conversation(
        &self,
        verdict: &mut SessionReopenVerdict,
        dir_missing: DirMissing,
        has_launch_intent: bool,
    ) -> std::result::Result<(), String> {
        let id = &verdict.session_id;
        if !has_launch_intent {
            return Err(format!(
                "session {id} has no saved launch contract, so its exact agent configuration cannot be restored"
            ));
        }
        if verdict.resume.is_empty() {
            return Err(
                "no conversation id was saved for this session, so there is nothing to resume"
                    .into(),
            );
        }
        let conversation = ConversationRef {
            harness: verdict.execution.agent.trim().into(),
            session: verdict.execution.session_id.clone(),
            id: verdict.resume.clone(),
            dir: verdict.execution.cwd.as_unverified_str().to_string(),
            dir_missing,
            ..ConversationRef::default()
        };
        let kind = Kind::from_wire(&verdict.kind).unwrap_or(Kind::Terminal);
        let found = self.conversation_resumable(conversation, kind).await;
        verdict.conversation_gone = found.gone;
        match found.resumable {
            true => Ok(()),
            false => Err(found.reason),
        }
    }

    pub async fn resumable_in_its_session(&self, conversation: ConversationRef) -> Availability {
        let kind = self.kind_of(conversation.session.as_str()).await;
        self.conversation_resumable(conversation, kind).await
    }

    /// Admits the folder for a start of the session. An empty one is the session's own.
    pub async fn admit_session_directory(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        directory: &str,
    ) -> Result<Admission> {
        let entry = self
            .store
            .across_profiles("look up ledger entry to admit session directory")
            .session_ledger_entry(id)
            .await;
        let entry =
            entry.ok_or_else(|| Error::new(format!("session {id} is not in the ledger")))?;
        let directory = match directory.trim() {
            "" => entry.directory.as_unverified_str(),
            _ => directory,
        };
        let host = entry.host.as_deref().unwrap_or_default();
        self.admit_present(ctx, id, host, directory).await
    }

    /// Whether a resume in a session of that kind could pick the conversation up.
    pub async fn conversation_resumable(
        &self,
        mut conversation: ConversationRef,
        kind: Kind,
    ) -> Availability {
        let adapter = self.adapter(&conversation.harness, kind);
        let (true, Ok(adapter)) = (self.knows_harness(&conversation.harness), adapter) else {
            return Availability {
                reason: format!(
                    "agent {} is not installed here, so its conversation cannot be resumed",
                    quote(&conversation.harness)
                ),
                ..Availability::default()
            };
        };
        if conversation.profile.is_empty() && !conversation.session.is_empty() {
            let owner = self
                .store
                .session_profile_id(conversation.session.as_str())
                .await;
            conversation.profile = owner.unwrap_or_default().into_inner();
        }
        let conversations = adapter.conversations();
        let asked = [conversation];
        let mut found = conversations.check(&CancelCtx::background(), &asked).await;
        found.remove(&asked[0]).unwrap_or_default()
    }

    pub async fn execution_return(
        &self,
        execution: &Execution,
        conversation: &str,
    ) -> WorktreeReturn {
        let entry = self
            .store
            .across_profiles("look up ledger entry for worktree return")
            .session_ledger_entry(execution.session_id.as_str())
            .await;
        let kind = entry.map_or(attn_protocol::SessionKind::Terminal, |entry| entry.kind);
        WorktreeReturn {
            host: match &execution.machine {
                Some(machine) => self.machine_for(machine).outpost().into(),
                None => String::new(),
            },
            target: ReopenTarget {
                session_id: execution.session_id.clone(),
                conversation: conversation.into(),
                cwd: execution.cwd.clone(),
                agent: execution.agent.clone(),
                kind,
                branch: execution.branch.clone(),
                repository: execution.repository_root.as_unverified_str().to_string(),
                repository_subdir: execution.repository_subdir.clone(),
            },
        }
    }

    /// Why the missing worktree of the session would not come back, or None when it would.
    pub async fn worktree_return_refusal(
        self: &Arc<Self>,
        execution: &Execution,
        conversation: &str,
    ) -> std::result::Result<Option<String>, NoAnswer> {
        let back = self.execution_return(execution, conversation).await;
        let asked = ReopenInspectMessage {
            cmd: ReopenInspectMessage::CMD.into(),
            host: back.host,
            target: back.target,
            has_launch_intent: true,
            ..ReopenInspectMessage::default()
        };
        let inspected = self.call(&CancelCtx::background(), asked).await;
        let inspected: ReopenInspection = inspected.map_err(error_of)?;
        let verdict = inspected.verdict;
        let comes_back =
            verdict.reopenable && verdict.actions.contains(&SessionReopenAction::Reopen);
        let refusal = verdict.reason.filter(|reason| !reason.is_empty());
        Ok(refusal.filter(|_| !comes_back))
    }

    /// Puts the worktree of a session back, once for all who ask for it at the same time.
    pub async fn return_to_worktree(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        back: WorktreeReturn,
    ) -> std::result::Result<ReopenWorktreeResult, NoReturn> {
        let (d, id) = (self.clone(), back.target.session_id.clone().into_inner());
        let returning = &self.conversations.returning;
        let returning =
            returning.get_or_init(|| SharedCalls::detached(self.life.clone(), "worktreeReturn"));
        let returned = returning.run(ctx, id, move |ctx| {
            Box::pin(async move {
                let returned = d.ask_for_worktree(&ctx, back).await;
                returned.map_err(|err| err.to_string())
            })
        });
        let returned = returned.await;
        let returned = returned.map_err(|err| NoReturn::Failed(Error::new(err)))?;
        match returned.refused {
            Some(why) => Err(NoReturn::Refused(why)),
            None => Ok(returned),
        }
    }

    async fn ask_for_worktree(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        back: WorktreeReturn,
    ) -> Result<ReopenWorktreeResult> {
        let WorktreeReturn { host, target } = back;
        let id = target.session_id.clone();
        let asked = ReopenWorktreeMessage {
            cmd: ReopenWorktreeMessage::CMD.into(),
            host: host.clone(),
            target,
            action: SessionReopenAction::Reopen,
            ..ReopenWorktreeMessage::default()
        };
        if host.is_empty() {
            return self.call(ctx, asked).await.map_err(error_of);
        }
        let limit = OUTPOST_WORKTREE_RETURN_TRIPWIRE;
        let mut deadline = self.clock.new_timer(OUTPOST_WORKTREE_RETURN_TIMER, limit);
        tokio::select! {
            answered = self.call(ctx, asked) => answered.map_err(error_of),
            _ = deadline.fired() => Err(Error::new(format!(
                "{host} did not put back the worktree of session {id} within {}",
                duration_string(limit)
            ))),
        }
    }

    /// The folder that a session which ran before starts in again. Puts its worktree back when it is gone.
    pub async fn admit_recorded_start(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        host: &str,
        directory: &SavedPath,
    ) -> Result<Admission> {
        let machine = self.store.wire_host(host).unwrap_or_default();
        if !machine.is_empty() {
            #[expect(
                clippy::disallowed_methods,
                reason = "the machine that starts it looks at the folder with with_ready"
            )]
            return Admission::recorded(id, &machine, directory.as_unverified_str());
        }
        let mut directory = LocalPath::saved_here(directory, "wire_host confirmed this machine");
        let mut key = self.shared_checkout_key(ctx, directory.as_str()).await;
        if (key.main_repo.is_empty() || key.branch.is_empty())
            && let Some(entry) = self
                .store
                .across_profiles("look up ledger entry to admit recorded session start")
                .session_ledger_entry(id)
                .await
        {
            let known = CheckoutKey::of(
                directory.as_str(),
                text(&entry.repository),
                text(&entry.branch),
            );
            let known = CheckoutKey::default().merged(known).await;
            if key.main_repo.is_empty() {
                key.main_repo = known.main_repo;
            }
            if key.branch.is_empty() {
                key.branch = known.branch;
            }
        }
        self.repositories.checkouts.await_restore(ctx, key).await?;
        let mut chat_without_folder = false;
        if Verdict::local(&directory).await.missing() {
            let entry = self
                .store
                .across_profiles("look up ledger entry to restore missing session directory")
                .session_ledger_entry(id)
                .await;
            let entry =
                entry.ok_or_else(|| Error::new(format!("session {id} is not in the ledger")))?;
            let execution = self.reopen_execution_from_ledger(&entry).await;
            let conversation = self.store.resume_session_id(id).await;
            let back = self.execution_return(&execution, &conversation).await;
            match self.return_to_worktree(ctx, back).await {
                Ok(returned) => {
                    directory = LocalPath::saved_here(
                        &returned.cwd,
                        "wire_host confirmed this session's worktree is on this machine",
                    );
                }
                Err(NoReturn::Refused(_)) if self.kind_of(id).await == Kind::Chat => {
                    chat_without_folder = true;
                }
                Err(why) => {
                    let gone = format!("its directory {directory} is gone");
                    return Err(why.into_error().within(&gone));
                }
            }
        }
        self.require_finished_checkout(directory.as_str()).await?;
        if !chat_without_folder {
            let there = Verdict::local(&directory).await;
            if let Some(err) = there.error() {
                let opening = format!("its directory {directory} cannot be opened");
                return Err(err.clone().within(&opening));
            }
            if !there.present() {
                let why = format!("its directory {directory} is not available");
                return Err(Error::new(why));
            }
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "its folder was looked at above, and a chat may start without one"
        )]
        let start = Admission::recorded(id, "", directory.as_str());
        start
    }

    /// Makes the worktree of the session again from its branch.
    pub async fn recreate_reopen_worktree_protected(
        &self,
        protection: &ForegroundProtection,
        verdict: &SessionReopenVerdict,
        action: &SessionReopenAction,
        lease: &mut CheckoutLease,
    ) -> Result<String> {
        let plan = &reopen_worktree_plan(verdict, action)?;
        let (ctx, repository) = (protection.ctx(), &plan.repository);
        self.store.monitor_worktree_repository(repository).await;
        let asked = BeforeCreate {
            main_repo: repository.clone(),
            branch: plan.branch.clone(),
            starting_from: plan.starting_from.clone(),
            requested_path: said(&plan.path),
        };
        self.dispatch_worktree_hooks(ctx, BEFORE_CREATE, &asked)
            .await?;
        let provided = self
            .dispatch_worktree_create_provider(ctx, &asked, false)
            .await?;
        let (path, branch, provider) = match provided {
            Some(provided) => {
                let path = canonical(&provided.path).await;
                let key = CheckoutKey::of(&path, repository, &provided.branch);
                lease.expand(ctx, key).await?;
                (path, provided.branch, provided.plugin)
            }
            None => {
                let key = CheckoutKey::of(&plan.path, repository, &plan.branch);
                let task = GitTask::interactive(GitTaskKind::WorktreeMutation);
                let stale = verdict.inspection.stale_registration;
                let git = &self.repositories.git;
                let add = |ctx, client| async move {
                    add_reopened_worktree(&ctx, &client, plan, stale).await
                };
                let branch = checkout_mutation(git, ctx, Some(lease), &key, task, add).await?;
                (plan.path.clone(), branch, String::new())
            }
        };
        let setup = self.setup_of_new_worktree(&provider);
        self.register_created_worktree(repository, &path, &branch, Some(setup))
            .await;
        let created = AfterCreate {
            main_repo: repository.clone(),
            path: path.clone(),
            branch,
        };
        self.dispatch_worktree_hooks(ctx, AFTER_CREATE, &created)
            .await?;
        Ok(path)
    }
}
