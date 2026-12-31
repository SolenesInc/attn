//! Whether the agent that last worked on a seed can go on, and where a new agent would.

use std::sync::Arc;

use attn_foundation::who::MemberKey;
use attn_garden::garden::{COLLECTION_DISPATCHES, Execution, Seed, closed};
use attn_git::checkout::{LocalPath, Verdict};
use attn_git::checkout_coordinator::UNFINISHED_CHECKOUT;
use attn_git::git_executor::{GitTask, GitTaskKind};
use attn_harness::harness::{Availability, ConversationRef, Kind};
use attn_protocol::{SeedContinuation, SessionID, SessionLedgerEntry};
use attn_rt::golang::{filepath, quote};
use attn_rt::{CancelCtx, files, pausepoint};

use crate::prelude::*;
use attnd_base::garden::continuations::{Continuation, Directory, NoAnswer, Purpose};
use attnd_base::garden::error::{Error, Result};
use attnd_base::garden::places::Place;
use attnd_base::garden::waits::Scrutiny;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const SOURCE_EXECUTION: &str = "execution";

const REUSE_CWD: &str = "reuse_cwd";

const RECREATE_BRANCH: &str = "recreate_branch";

const NEEDS_PLACEMENT: &str = "placement_required";

#[methods]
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

/// The machine that an execution ran on.
pub enum Ran {
    Nowhere,
    Here,
    On { host: String, name: String },
}

impl Ran {
    pub fn outpost(&self) -> &str {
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

#[methods]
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
        let id = seed.last_execution_id.as_str().trim();
        if id.is_empty() {
            return None;
        }
        let mut execution = self.garden_dispatch(id).await?;
        let store = self.store.across_profiles(
            "seed continuation checks whether last execution session moved profiles",
        );
        let entry = store.session_ledger_entry(id).await;
        let profile = match &entry {
            Some(entry) => Some(entry.profile_id.clone()),
            None => {
                let live = store.session(id).await;
                live.map(|live| live.profile_id)
            }
        };
        if profile.is_some_and(|profile| profile.as_str() != seed.profile_id) {
            return Some(Execution {
                session_id: SessionID::new(id),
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
        let entry = self
            .store
            .across_profiles("seed resume member lookup reads execution ledger entry")
            .session_ledger_entry(executed)
            .await?;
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
        let cwd = execution.cwd.trimmed();
        if cwd.is_empty() {
            return (Directory::Unknown, None);
        }
        match ran {
            Ran::Nowhere => (Directory::Unknown, None),
            Ran::Here => {
                let cwd = LocalPath::saved_here(&cwd, "the execution ran here");
                let checkouts = &self.repositories.checkouts;
                if checkouts.covering_restore(cwd.as_str()).await.is_some() {
                    return (Directory::Missing, None);
                }
                match self.require_finished_checkout(cwd.as_str()).await {
                    Ok(()) => ((&Verdict::local(&cwd).await).into(), None),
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
                    .inspect_remote_checkout(
                        &CancelCtx::background(),
                        host,
                        execution.cwd.as_unverified_str(),
                    )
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
        let kind = Kind::from_wire(&entry.kind).unwrap_or(Kind::Terminal);
        let (session, agent, profile) = (&entry.id, &conversation.harness, &entry.profile_id);
        let id = &conversation.id;
        let readiness = self.placed_conversation_readiness(
            session.as_str(),
            host,
            agent,
            kind,
            profile.as_str(),
            id,
            false,
        );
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
        let member = self.seed_resume_member(seed, session.as_str()).await;
        if !was_saved && member.is_none() {
            return None;
        }
        let ran = self.ran_on(&execution).await;
        let entry = self
            .store
            .across_profiles("seed continuation inspects execution ledger entry")
            .session_ledger_entry(session.as_str())
            .await;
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
            found.kept_conversation = self.kept_conversation_for_session(session.as_str()).await;
        }
        let of_profile = |entry: &&SessionLedgerEntry| entry.profile_id.as_str() == seed.profile_id;
        if let Some(entry) = entry.as_ref().filter(of_profile) {
            let resume = self.store.resume_session_id(entry.id.as_str()).await;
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
        if !purpose.judges_wake() && self.session_live(session.as_str()).await {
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
        if self.store.launch_intent(session.as_str()).await.is_none() {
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
            dir: cwd.into_unverified_string(),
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
        let cwd = LocalPath::saved_here(&execution.cwd, "machine matched this machine");
        let cwd = self.place(&machine, cwd.as_str()).await.path;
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
        let repo = execution.repository_root.trimmed();
        let branch = execution.branch.trim();
        if !here || repo.is_empty() || branch.is_empty() {
            return Err("the saved execution has no verified repository and branch");
        }
        let Some(target) = self.saved_worktree_root(execution).await else {
            return Err("the saved worktree location could not be reconstructed");
        };
        let saved = Verdict::local(&LocalPath::here(&target)).await;
        if saved.error().is_some() {
            return Err("the saved worktree location could not be verified");
        }
        if !saved.missing() {
            return Err("the saved worktree location already exists");
        }
        let repo = LocalPath::saved_here(&repo, "`here` read its machine");
        let looked = repo.as_str().to_string();
        if files::outside(move |fs| fs.metadata(&looked))
            .await
            .is_err()
        {
            return Err("the saved repository is unavailable");
        }
        let ctx = CancelCtx::background();
        let looking = GitTask::interactive(GitTaskKind::Garden);
        let git = &self.repositories.git;
        let repo_path = repo.as_str();
        let looked = git.run(&ctx, looking, |ctx, client| async move {
            match client.ref_exists(&ctx, repo_path, branch).await? {
                true => Ok(Some(client.observe_live_worktrees(&ctx, repo_path).await?)),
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
        for session in self
            .store
            .across_profiles("directory removal captures garden executions across all profiles")
            .sessions("")
            .await
        {
            let Some(on) = self.session_machine(session.id.as_str()).await else {
                continue;
            };
            let within = match self.local_directory(&session).await {
                Some(dir) => self.place("", dir.as_str()).await,
                None => Place {
                    machine: on,
                    path: match session.directory.trimmed() {
                        dir if dir.is_empty() => String::new(),
                        dir => filepath::clean(dir.as_unverified_str()),
                    },
                },
            };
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
            let id = seed.last_execution_id.as_str().trim();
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
            let root = execution.repository_root.trimmed();
            let same = match &execution.machine {
                Some(machine) if self.machine_id_of(machine) == self.store.machine_id() => {
                    let local =
                        LocalPath::saved_here(&root, "execution.machine matched this machine");
                    self.place(machine, local.as_str()).await == *repo
                }
                Some(machine) => {
                    Place {
                        machine: self.machine_id_of(machine),
                        path: match root.is_empty() {
                            true => String::new(),
                            false => filepath::clean(root.as_unverified_str()),
                        },
                    } == *repo
                }
                None => !root.is_empty() && filepath::clean(root.as_unverified_str()) == repo.path,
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
