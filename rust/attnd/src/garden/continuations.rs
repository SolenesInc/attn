//! Whether the agent that last worked on a seed can go on, and where a new agent would.

use attn_foundation::who::MemberKey;
use attn_garden::garden::{COLLECTION_DISPATCHES, Execution, Seed, closed};
use attn_git::checkout::Verdict;
use attn_harness::harness::{Availability, ConversationRef, Kind};
use attn_protocol::{KeptConversation, SeedContinuation, SessionLedgerEntry};
use attn_rt::CancelCtx;
use attn_rt::files;
use attn_rt::golang::{filepath, quote};
use attn_rt::pausepoint;
use std::sync::Arc;

use super::commands::some_text;
use super::error::{Error, Result};
use super::places::Place;
use super::waits::Scrutiny;
use crate::daemon::Daemon;
use crate::machines::awaited::bridge_answered;
use crate::pausepoints;
use crate::repositories::checkout_coordinator::UNFINISHED_CHECKOUT;
use crate::repositories::git_executor::{GitTask, GitTaskKind};

const SOURCE_EXECUTION: &str = "execution";

const REUSE_CWD: &str = "reuse_cwd";
const RECREATE_BRANCH: &str = "recreate_branch";
const NEEDS_PLACEMENT: &str = "placement_required";

/// What is known of the folder that an execution ran in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Directory {
    Present,
    Missing,
    Unavailable,
    /// No folder or no machine was saved.
    Unknown,
    /// It is on an outpost that nobody asked.
    Unchecked,
    Unreachable,
}

impl Directory {
    pub fn as_str(self) -> &'static str {
        match self {
            Directory::Present => "present",
            Directory::Missing => "missing",
            Directory::Unavailable => "unavailable",
            Directory::Unknown => "unknown",
            Directory::Unchecked => "unchecked",
            Directory::Unreachable => "unreachable",
        }
    }
}

impl From<&Verdict> for Directory {
    fn from(folder: &Verdict) -> Directory {
        if folder.present() {
            Directory::Present
        } else if folder.missing() {
            Directory::Missing
        } else {
            Directory::Unavailable
        }
    }
}

/// Why somebody asks for a continuation, which decides how much is looked at.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// To show it. An outpost is not asked.
    Show,
    /// To say whether a wait could wake it.
    Wake(Scrutiny),
    /// To resume it. The machine that it ran on is asked.
    Resume,
}

impl Purpose {
    fn judges_wake(self) -> bool {
        matches!(self, Purpose::Wake(_))
    }

    /// Whether to find out if a missing worktree can be put back.
    fn checks_return(self) -> bool {
        matches!(
            self,
            Purpose::Resume | Purpose::Wake(Scrutiny::VerifyReturn)
        )
    }
}

/// Why another part of attn, or another machine, gave no answer.
pub struct NoAnswer {
    pub text: String,
    /// The machine was reached, and refused.
    pub answered: bool,
}

impl From<attn_git::Error> for NoAnswer {
    fn from(err: attn_git::Error) -> NoAnswer {
        NoAnswer {
            answered: bridge_answered(&err),
            text: err.to_string(),
        }
    }
}

pub struct Continuation {
    pub execution: Execution,
    /// The name of the outpost that the execution ran on, or the empty string.
    pub outpost: String,
    /// The harness's own id of the conversation.
    pub resume: String,
    source: &'static str,
    session_live: bool,
    pub directory: Directory,
    kept_conversation: Option<KeptConversation>,
    pub resume_available: bool,
    pub resume_reason: String,
    pub check_failed: bool,
    pub outpost_lost: bool,
    placement: &'static str,
    placement_reason: String,
}

impl From<Continuation> for SeedContinuation {
    fn from(from: Continuation) -> SeedContinuation {
        let execution = from.execution;
        SeedContinuation {
            execution_id: execution.session_id.to_string(),
            kept_conversation: from.kept_conversation,
            source: from.source.into(),
            session_live: from.session_live,
            directory_state: from.directory.as_str().into(),
            resume_available: from.resume_available,
            handover_placement: from.placement.into(),
            outpost: some_text(&from.outpost),
            native_conversation_id: some_text(&from.resume),
            repository_root: some_text(execution.repository_root.trim()),
            repository_subdir: some_text(execution.repository_subdir.trim()),
            branch: some_text(execution.branch.trim()),
            resume_reason: some_text(from.resume_reason.trim()),
            placement_reason: some_text(from.placement_reason.trim()),
            agent: execution.agent,
            cwd: execution.cwd,
        }
    }
}

/// The machine that an execution ran on.
enum Ran {
    Nowhere,
    Here,
    On { host: String, name: String },
}

impl Ran {
    fn outpost(&self) -> &str {
        match self {
            Ran::On { name, .. } => name,
            _ => "",
        }
    }

    fn on_it(&self) -> String {
        match self.outpost() {
            "" => String::new(),
            name => format!(" on outpost {}", quote(name)),
        }
    }
}

impl Daemon {
    async fn ran_on(&self, execution: &Execution) -> Ran {
        let Some(machine) = &execution.machine else {
            return Ran::Nowhere;
        };
        let host = self.machine_id_of(machine);
        if host == self.store.machine_id() {
            return Ran::Here;
        }
        let name = self.outpost_name(&host).await;
        Ran::On { host, name }
    }

    /// The last execution of a seed. One whose session moved to another profile keeps only its id.
    async fn saved_execution(&self, seed: &Seed) -> Option<Execution> {
        let id = seed.last_execution_id.trim();
        if id.is_empty() {
            return None;
        }
        let mut execution = self.garden_dispatch(id).await?;
        let entry = self.store.session_ledger_entry(id).await;
        let profile = match &entry {
            Some(entry) => Some(entry.profile_id.clone()),
            None => {
                let live = self.store.session(id).await;
                live.map(|live| live.profile_id)
            }
        };
        if profile.is_some_and(|profile| profile != seed.profile_id) {
            return Some(Execution {
                session_id: id.into(),
                ..Execution::default()
            });
        }
        if let Some(entry) = entry {
            execution.session_id = entry.id;
            execution.cwd = entry.directory;
            execution.agent = entry.agent;
        }
        Some(execution)
    }

    /// The crew member that goes on with a seed: its tender, or the member that worked on a seed that nobody tends.
    pub async fn seed_resume_member(&self, seed: &Seed, executed: &str) -> Option<MemberKey> {
        if let Some(tender) = &seed.tender {
            return tender.as_member().cloned();
        }
        let executed = executed.trim();
        if executed.is_empty() {
            return None;
        }
        let entry = self.store.session_ledger_entry(executed).await?;
        MemberKey::parse(entry.member_key.as_deref().unwrap_or_default()).ok()
    }

    pub async fn outpost_unreachable_reason(&self, host: &str) -> String {
        match self.outpost_named(host).await {
            Err(unknown) => unknown,
            Ok(name) => {
                format!(
                    "outpost {} is unreachable; Resume returns when it is back",
                    quote(&name)
                )
            }
        }
    }

    /// Looks at the folder of an execution, with why it could not be looked at.
    async fn inspect_directory(
        self: &Arc<Self>,
        execution: &Execution,
        ran: &Ran,
        purpose: Purpose,
    ) -> (Directory, Option<String>) {
        let cwd = execution.cwd.trim();
        if cwd.is_empty() {
            return (Directory::Unknown, None);
        }
        match ran {
            Ran::Nowhere => (Directory::Unknown, None),
            Ran::Here => {
                let checkouts = &self.repositories.checkouts;
                if checkouts.covering_restore(cwd).await.is_some() {
                    return (Directory::Missing, None);
                }
                match self.require_finished_checkout(cwd).await {
                    Ok(()) => ((&Verdict::local(cwd).await).into(), None),
                    Err(err) if err.is_named(UNFINISHED_CHECKOUT) => {
                        (Directory::Unavailable, Some(err.to_string()))
                    }
                    Err(err) => (
                        Directory::Unavailable,
                        Some(unchecked_directory(&err.to_string())),
                    ),
                }
            }
            Ran::On { host, .. } if purpose == Purpose::Resume => {
                pausepoint::at(pausepoints::TENDER_DIRECTORY_INSPECTING).await;
                let seen = self
                    .inspect_remote_checkout(&CancelCtx::background(), host, &execution.cwd)
                    .await;
                match seen.map_err(NoAnswer::from) {
                    Ok(seen) => ((&Verdict::decide(Ok(seen))).into(), None),
                    Err(no) if no.answered => {
                        (Directory::Unavailable, Some(unchecked_directory(&no.text)))
                    }
                    Err(no) => (Directory::Unreachable, Some(no.text)),
                }
            }
            Ran::On { host, .. } => match self.outpost_is_connected(host).await {
                true => (Directory::Unchecked, None),
                false => (Directory::Unreachable, None),
            },
        }
    }

    async fn check_resume(
        self: &Arc<Self>,
        conversation: ConversationRef,
        ran: &Ran,
        entry: &SessionLedgerEntry,
        purpose: Purpose,
    ) -> Availability {
        let resumable = Availability {
            resumable: true,
            ..Availability::default()
        };
        let Ran::On { host, name } = ran else {
            return match purpose {
                Purpose::Wake(Scrutiny::PresumeReturn) => resumable,
                _ => self.resumable_in_its_session(conversation).await,
            };
        };
        if purpose != Purpose::Resume {
            return resumable;
        }
        let kind = Kind::read(&entry.kind).unwrap_or(Kind::Terminal);
        let (session, agent, profile) = (&entry.id, &conversation.harness, &entry.profile_id);
        let id = &conversation.id;
        let readiness =
            self.placed_conversation_readiness(session, host, agent, kind, profile, id, false);
        match readiness.await {
            Err(err) => Availability {
                reason: err.to_string(),
                check_failed: true,
                outpost_lost: !self.bridge_answered(&err),
                ..Availability::default()
            },
            Ok(readiness) if !readiness.known => Availability {
                reason: format!(
                    "conversation {} is no longer in {}'s storage on outpost {}",
                    conversation.id,
                    conversation.harness,
                    quote(name)
                ),
                ..Availability::default()
            },
            Ok(_) => resumable,
        }
    }

    pub async fn continuation(
        self: &Arc<Self>,
        seed: &Seed,
        purpose: Purpose,
    ) -> Option<Continuation> {
        let saved = self.saved_execution(seed).await;
        let source = saved.as_ref().map_or("", |_| SOURCE_EXECUTION);
        let was_saved = saved.is_some();
        let execution = saved.unwrap_or_default();
        let session = execution.session_id.clone();
        let member = self.seed_resume_member(seed, &session).await;
        if !was_saved && member.is_none() {
            return None;
        }
        let ran = self.ran_on(&execution).await;
        let entry = self.store.session_ledger_entry(&session).await;
        let (directory, uninspected) = self.inspect_directory(&execution, &ran, purpose).await;
        let mut found = Continuation {
            execution,
            outpost: String::new(),
            resume: String::new(),
            source,
            session_live: false,
            directory,
            kept_conversation: None,
            resume_available: false,
            resume_reason: String::new(),
            check_failed: false,
            outpost_lost: false,
            placement: NEEDS_PLACEMENT,
            placement_reason: String::new(),
        };
        if !purpose.judges_wake() {
            found.kept_conversation = self.kept_conversation_for_session(&session).await;
        }
        let of_profile = |entry: &&SessionLedgerEntry| entry.profile_id == seed.profile_id;
        if let Some(entry) = entry.as_ref().filter(of_profile) {
            let resume = self.store.resume_session_id(&entry.id).await;
            found.resume = resume.trim().into();
        }
        if let Some(member) = member {
            match self.retired_member_refusal(&member).await {
                Some(retired) => found.resume_reason = retired.to_string(),
                None => found.resume_available = true,
            }
            self.plan_placement(&mut found, &ran, purpose).await;
            return Some(found);
        }
        found.outpost = ran.outpost().into();
        if !purpose.judges_wake() && self.session_live(&session).await {
            found.session_live = true;
            found.resume_available = true;
            match directory {
                Directory::Present => found.placement = REUSE_CWD,
                _ => {
                    found.placement_reason = "choose a reachable place for the new agent".into();
                }
            }
            return Some(found);
        }
        self.plan_placement(&mut found, &ran, purpose).await;
        let Some(entry) = entry else {
            found.resume_reason = "the original session is no longer in the ledger".into();
            return Some(found);
        };
        match self
            .judge_resume(&mut found, &ran, &entry, uninspected, purpose)
            .await
        {
            Ok(()) => found.resume_available = true,
            Err(reason) => found.resume_reason = reason,
        }
        Some(found)
    }

    /// Whether the conversation of a closed session can go on, with the reason when it cannot.
    async fn judge_resume(
        self: &Arc<Self>,
        found: &mut Continuation,
        ran: &Ran,
        entry: &SessionLedgerEntry,
        uninspected: Option<String>,
        purpose: Purpose,
    ) -> std::result::Result<(), String> {
        let session = found.execution.session_id.clone();
        if self.store.launch_intent(&session).await.is_none() {
            return Err("the session ledger has no saved launch contract".into());
        }
        let unreachable = match (found.directory, ran) {
            (Directory::Unreachable, Ran::On { host, .. }) => {
                Some(self.outpost_unreachable_reason(host).await)
            }
            _ => None,
        };
        if let Some(why) = uninspected {
            found.check_failed = true;
            found.outpost_lost = unreachable.is_some();
            return Err(unreachable.unwrap_or(why));
        }
        let cwd = found.execution.cwd.clone();
        match found.directory {
            Directory::Present | Directory::Unchecked => {}
            Directory::Missing if !purpose.checks_return() => {}
            Directory::Missing => {
                let returning = self.worktree_return_refusal(&found.execution, &found.resume);
                match returning.await {
                    Ok(None) => {}
                    Ok(Some(refusal)) => {
                        return Err(format!(
                            "the original directory no longer exists{}: {cwd}; {refusal}",
                            ran.on_it()
                        ));
                    }
                    Err(no) => {
                        found.check_failed = true;
                        found.outpost_lost = !ran.outpost().is_empty() && !no.answered;
                        return Err(format!(
                            "whether the worktree{} at {cwd} can come back could not be checked: {}",
                            ran.on_it(),
                            no.text
                        ));
                    }
                }
            }
            Directory::Unknown => return Err("the original directory was not saved".into()),
            Directory::Unreachable => {
                found.check_failed = true;
                return Err(unreachable.unwrap_or_default());
            }
            Directory::Unavailable => {
                return Err(format!(
                    "the original directory cannot be opened{}: {cwd}",
                    ran.on_it()
                ));
            }
        }
        let agent = found.execution.agent.trim();
        if found.resume.is_empty() || agent.is_empty() {
            return Err("the original conversation identity is unavailable".into());
        }
        let conversation = ConversationRef {
            harness: agent.into(),
            session,
            id: found.resume.clone(),
            dir: cwd,
            ..ConversationRef::default()
        };
        let available = self.check_resume(conversation, ran, entry, purpose).await;
        if available.resumable {
            return Ok(());
        }
        found.check_failed = available.check_failed;
        found.outpost_lost = available.outpost_lost;
        Err(format!(
            "the original conversation is unavailable: {}",
            available.reason
        ))
    }

    /// Where a new agent for the seed could work.
    async fn plan_placement(&self, found: &mut Continuation, ran: &Ran, purpose: Purpose) {
        if purpose.judges_wake() {
            return;
        }
        if !ran.outpost().is_empty() {
            found.placement_reason = format!(
                "the original directory is on outpost {}; choose a directory for the new agent",
                quote(ran.outpost())
            );
            return;
        }
        match found.directory {
            Directory::Present => found.placement = REUSE_CWD,
            Directory::Missing => match self.branch_can_be_recreated(&found.execution).await {
                Ok(()) => found.placement = RECREATE_BRANCH,
                Err(reason) => found.placement_reason = reason.into(),
            },
            Directory::Unknown => {
                found.placement_reason = "choose a directory for the new agent".into();
            }
            _ => {
                found.placement_reason = "the original directory could not be verified".into();
            }
        }
    }

    /// The top folder of the worktree that an execution of this machine ran in.
    pub async fn saved_worktree_root(&self, execution: &Execution) -> Option<String> {
        let machine = self.machine_id_of(execution.machine.as_deref()?);
        if machine != self.store.machine_id() {
            return None;
        }
        let cwd = self.place(&machine, &execution.cwd).await.path;
        if cwd.is_empty() {
            return None;
        }
        let subdir = filepath::clean(execution.repository_subdir.trim());
        if subdir == "." {
            return Some(cwd);
        }
        if filepath::is_abs(&subdir) || subdir == ".." || subdir.starts_with("../") {
            return None;
        }
        let root = subdir
            .split('/')
            .fold(cwd.clone(), |folder, _| filepath::dir(&folder));
        let root = self.place(&machine, &root).await.path;
        let back = filepath::join(&[&root, &subdir]);
        (self.place(&machine, &back).await.path == cwd).then_some(root)
    }

    async fn branch_can_be_recreated(
        &self,
        execution: &Execution,
    ) -> std::result::Result<(), &'static str> {
        let here = execution
            .machine
            .as_deref()
            .map(|id| self.machine_id_of(id));
        let here = here.is_some_and(|id| id == self.store.machine_id());
        let (repo, branch) = (execution.repository_root.trim(), execution.branch.trim());
        if !here || repo.is_empty() || branch.is_empty() {
            return Err("the saved execution has no verified repository and branch");
        }
        let Some(target) = self.saved_worktree_root(execution).await else {
            return Err("the saved worktree location could not be reconstructed");
        };
        let saved = Verdict::local(&target).await;
        if saved.error().is_some() {
            return Err("the saved worktree location could not be verified");
        }
        if !saved.missing() {
            return Err("the saved worktree location already exists");
        }
        let looked = repo.to_string();
        if files::outside(move |fs| fs.metadata(&looked))
            .await
            .is_err()
        {
            return Err("the saved repository is unavailable");
        }
        let ctx = CancelCtx::background();
        let looking = GitTask::interactive(GitTaskKind::Garden);
        let git = &self.repositories.git;
        let looked = git.run(&ctx, looking, |ctx, client| async move {
            match client.ref_exists(&ctx, repo, branch).await? {
                true => Ok(Some(client.observe_live_worktrees(&ctx, repo).await?)),
                false => Ok(None),
            }
        });
        let looked = looked.await;
        let looked = looked.map_err(|_| "the saved repository could not be inspected")?;
        let Some(worktrees) = looked else {
            return Err("the saved branch no longer exists");
        };
        match worktrees.iter().any(|at| at.branch.trim() == branch) {
            true => Err("the saved branch is already checked out"),
            false => Ok(()),
        }
    }

    pub async fn seed_continuation(self: &Arc<Self>, seed: &Seed) -> Option<SeedContinuation> {
        let found = self.continuation(seed, Purpose::Show).await;
        found.map(SeedContinuation::from)
    }

    /// Saves what the sessions in a folder were working in, before the folder goes away.
    pub async fn capture_garden_executions_in_directory(
        self: &Arc<Self>,
        machine: &str,
        path: &str,
    ) {
        let removed = self.place(machine, path).await;
        for session in self.store.sessions("").await {
            let Some(on) = self.session_machine(&session.id).await else {
                continue;
            };
            let within = self.place(&on, &session.directory).await;
            if !within.at_or_below(&removed) {
                continue;
            }
            if let Err(err) = self.capture_session_execution(&session).await {
                self.logf(&format!(
                    "garden: preserving execution {} before directory removal: {err}",
                    session.id
                ));
            }
        }
    }

    /// Whether an open seed last worked on this branch, which then stays.
    pub async fn garden_keeps_branch(&self, machine: &str, repository: &str, branch: &str) -> bool {
        let (repo, branch) = (self.place(machine, repository).await, branch.trim());
        if repo.path.is_empty() || branch.is_empty() {
            return false;
        }
        match self.open_seed_works_on(&repo, branch).await {
            Ok(works) => works,
            Err(err) => {
                self.logf(&format!(
                    "garden: checking whether {repository} still owns branch {branch}: {err}"
                ));
                true
            }
        }
    }

    async fn open_seed_works_on(&self, repo: &Place, branch: &str) -> Result<bool> {
        let read = self.remembered_garden_seeds().await;
        let read = read.map_err(|err| Error::Other(format!("reading seeds: {err}")))?;
        let of = self.garden_collection(COLLECTION_DISPATCHES).await;
        let of = of.map_err(executions_unread)?;
        for seed in read.seeds.iter().filter(|seed| !closed(&seed.status)) {
            let id = seed.last_execution_id.trim();
            if id.is_empty() {
                continue;
            }
            let doc = self.documents.get(&of, id).await;
            let Some(doc) = doc.map_err(executions_unread)? else {
                continue;
            };
            let execution = match Execution::decode(doc.body.as_bytes()) {
                Ok(execution) => execution,
                Err(err) => {
                    self.logf(&format!(
                        "worktree sweep: seed {} has an unreadable execution: {err}",
                        seed.id
                    ));
                    continue;
                }
            };
            if execution.branch.trim() != branch {
                continue;
            }
            let root = &execution.repository_root;
            let same = match &execution.machine {
                Some(machine) => self.place(machine, root).await == *repo,
                None => !root.trim().is_empty() && filepath::clean(root.trim()) == repo.path,
            };
            if same {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

fn executions_unread(err: impl std::fmt::Display) -> Error {
    Error::Other(format!("reading seed executions: {err}"))
}

fn unchecked_directory(err: &str) -> String {
    format!("the original directory could not be checked: {err}")
}
