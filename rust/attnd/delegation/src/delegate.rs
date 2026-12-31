use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::crashpoint;
use attn_foundation::delegationprefs::Resolved;
use attn_foundation::launchmodel::ModelChoice;
use attn_foundation::protocol::AGENT_SHELL;
use attn_foundation::who::Party;
use attn_garden::garden::Execution;
use attn_garden::profiles::Profile;
use attn_git::checkout::{Admission, Target};
use attn_git::worktree_maintenance::{CleanupProtection, ForegroundProtection};
use attn_harness::harness::{Kind, Request};
use attn_protocol::{
    AgentCatalogMessage, AgentCatalogResult, CreateWorktreeFromBranchMessage,
    CreateWorktreeMessage, DelegateAssignmentKind, DelegateResult, DelegateWorktreeRequest,
    DelegationWorktreeOwner, HarnessModel, ProfileErrorCode, ProfileID, ProfileRef, Session,
    SessionID, SessionPlacement, SpawnSessionMessage, WorktreeCreation,
};
use attn_rt::golang::text::{equal_fold, to_lower};
use attn_rt::golang::{filepath, quote};
use attn_rt::{CancelCtx, pausepoint};
use attn_store::{DelegationOperationRecord, Kind as StoreKind, SESSION_NAME_RUNES};
use attn_transcript::prompts::{
    delegation_execution_guidance, delegation_opening_with_guidance, render_text,
};

use crate::delegate_request::{DelegationLaunch, said};
use crate::delegate_seed::Delegate;
use crate::prelude::*;
use crate::seed_handover::Handover;
use attnd_base::delegation::delegation_operation::accepted_profile;
use attnd_base::pausepoints;
use attnd_base::sessions::launch_model::LaunchTarget;
use attnd_base::sessions::session_profile::LaunchPlacement;
use attnd_base::sessions::spawn_pipeline::SpawnPolicy;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const REUSED: &str = "reused";

const CREATED: &str = "created";

const DEFAULT_EFFORT: &str = "medium";

/// Why no agent came of a delegation.
#[derive(Debug)]
pub enum LaunchFailure {
    /// The daemon stopped first. The next start goes on with the delegation.
    Interrupted,
    /// The agent ended before its first turn, which its seed tells already.
    Exited(String),
    Failed(HandlerError),
}

impl fmt::Display for LaunchFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LaunchFailure::Interrupted => {
                f.write_str("the daemon stopped before the delegate's first turn")
            }
            LaunchFailure::Exited(why) => f.write_str(why),
            LaunchFailure::Failed(err) => err.fmt(f),
        }
    }
}

impl<E: Into<HandlerError>> From<E> for LaunchFailure {
    fn from(err: E) -> LaunchFailure {
        LaunchFailure::Failed(err.into())
    }
}

/// The agent that a delegation runs, once its harness has agreed to it.
#[derive(Clone, Debug)]
pub struct Worker {
    agent: String,
    kind: Kind,
    model: String,
    effort: String,
}

/// Binds the agent to its seed. It runs just before the agent starts, and again when a later run starts it anew.
struct Tending {
    d: Arc<Daemon>,
    launch: Arc<DelegationLaunch>,
    handover: Option<Handover>,
    operation_id: String,
    session: SessionID,
    seed_id: String,
    agent: String,
    from_chief: bool,
    profile_id: String,
    /// What is known of the checkout, or the folder to look at.
    checkout: Result<Execution, String>,
}

/// What a start needs beside the request.
struct Start {
    session: SessionID,
    profile_id: String,
    placement: Option<LaunchPlacement>,
    admission: Admission,
    name: String,
    seed_title: String,
}

/// What goes with a role: its words to the agent, and the workflow skill.
#[derive(Default)]
pub struct RoleTerms {
    guidance: String,
    install_workflow_skill: bool,
    require_workflow_skill: bool,
}

fn shortened(name: &str, runes: usize) -> String {
    let kept: String = name.chars().take(runes).collect();
    match kept.len() == name.len() {
        true => kept,
        false => kept
            .trim_end_matches(['-', '_', '.', ' ', '\t'])
            .to_string(),
    }
}

fn harness_id(name: &str) -> String {
    to_lower(name.trim())
}

/// The harness and the kind of session that a delegation asks for: what it names, else those of the source session.
pub fn delegation_harness(
    source: Option<&Session>,
    agent: Option<&str>,
    kind: Option<&str>,
) -> (String, String) {
    let mut named = harness_id(agent.unwrap_or_default());
    let mut asked = kind.unwrap_or_default().to_string();
    if named.is_empty()
        && let Some(source) = source.filter(|source| harness_id(&source.agent) != AGENT_SHELL)
    {
        named = harness_id(&source.agent);
        if asked.is_empty() {
            asked = source.kind.as_str().to_owned();
        }
    }
    if asked.is_empty() {
        asked = Kind::Terminal.as_str().into();
    }
    (named, asked)
}

impl Tending {
    pub async fn bind(&self) -> Result<(), HandlerError> {
        let (d, launch) = (&self.d, &self.launch);
        let observed = match &self.checkout {
            Ok(observed) => observed.clone(),
            Err(directory) => {
                let host = launch.host();
                let inspection = d.require_checkout(host, directory, None).await?;
                d.delegation_execution(self.session.as_str(), host, &self.agent, &inspection)
            }
        };
        let delegate = Delegate {
            session: &self.session,
            operation_id: &self.operation_id,
            source: launch.source(),
            by: launch.by.as_ref(),
            profile_id: &self.profile_id,
            from_chief: self.from_chief,
            observed,
        };
        match self.handover {
            None => d.tend_delegated_seed(&self.seed_id, delegate).await?,
            Some(Handover::ToBind) => d
                .bind_seed_handover(launch, delegate)
                .await
                .map_err(|err| format!("bind seed handover: {err}"))?,
            Some(Handover::Bound) => {}
        }
        crashpoint::at("delegation-seed-tended").await;
        d.push_monitor_policy(self.session.as_str()).await;
        let (words, by) = (launch.authorization(), launch.by.as_ref());
        d.save_seed_authorization(&self.seed_id, words, by, launch.source())
            .await?;
        Ok(())
    }
}

/// A live session that works in a checkout.
pub struct Occupant {
    session: SessionID,
    profile: String,
}

fn occupants_as_seen_in(profile: &str, occupants: &[Occupant]) -> String {
    let own = occupants.iter().filter(|other| other.profile == profile);
    let own: Vec<&str> = own.map(|other| other.session.as_str()).collect();
    match own.is_empty() {
        true => "an active Attn session of another profile".into(),
        false => format!("active Attn session {}", own.join(", ")),
    }
}

#[methods]
impl Daemon {
    async fn validate_delegation_name(
        &self,
        name: &str,
        placement: &LaunchPlacement,
    ) -> Result<(), HandlerError> {
        let name = name.trim();
        if name.is_empty() {
            return Err("a name is required; pass --name".into());
        }
        let quoted = quote(name);
        if name == "." || name == "/" {
            return Err(format!("{quoted} is not a usable name; pass --name").into());
        }
        if name.chars().count() > SESSION_NAME_RUNES {
            return Err(format!(
                "name {quoted} is too long (max {SESSION_NAME_RUNES} characters); pass a shorter --name"
            )
            .into());
        }
        if self.desktop_label_taken(name, placement).await? {
            return Err(format!(
                "session name {quoted} is already used on this desktop; pass a unique --name"
            )
            .into());
        }
        Ok(())
    }

    async fn desktop_label_taken(
        &self,
        name: &str,
        placement: &LaunchPlacement,
    ) -> Result<bool, HandlerError> {
        let id = &placement.desktop_id;
        let desktop = match self
            .store
            .across_profiles("delegation name check looks up target desktop by id")
            .get_desktop(id)
            .await
        {
            Ok(desktop) => desktop,
            Err(err) if err.is(StoreKind::Profile(ProfileErrorCode::NotFound)) => return Ok(false),
            Err(err) => {
                let name = quote(name);
                return Err(format!("read desktop {id} to check the name {name}: {err}").into());
            }
        };
        let ps = self.store.for_profile(desktop.profile_id.as_str());
        for pane in desktop.panes {
            let existing = ps.session(pane.session_id.as_str()).await;
            if existing.is_some_and(|existing| equal_fold(existing.label.trim(), name)) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// A name after the seed or the folder, with a number when the desktop has it already.
    async fn derived_delegation_name(
        &self,
        seed_title: &str,
        directory: &str,
        placement: &LaunchPlacement,
    ) -> Result<String, HandlerError> {
        let base = match seed_title {
            "" => filepath::base(directory),
            title => title,
        };
        let mut name = shortened(base, SESSION_NAME_RUNES);
        let mut n = 2;
        while self.desktop_label_taken(&name, placement).await? {
            let suffix = format!(" ({n})");
            name = shortened(base, SESSION_NAME_RUNES - suffix.len()) + &suffix;
            n += 1;
        }
        self.validate_delegation_name(&name, placement).await?;
        Ok(name)
    }

    /// The harness and the kind, once the harness takes a first prompt from attn.
    pub async fn resolve_delegation_agent(
        &self,
        agent: &str,
        kind: &str,
    ) -> Result<(String, Kind), HandlerError> {
        if agent.is_empty() {
            let choices = self.harness_choices().await;
            return Err(format!(
                "a delegation from a shell names its harness: pass --agent, {choices}"
            )
            .into());
        }
        let harness = self.harnesses().find(agent)?;
        let kind = Kind::read(kind).ok_or_else(|| {
            let id = quote(&harness.id);
            format!("agent {id} does not run in a {kind} session")
        })?;
        let adapter = self.harnesses().adapter(&harness.id, kind)?;
        let asked = Request {
            initial_prompt: true,
            ..Request::default()
        };
        harness.accept(&adapter.facts(), &asked)?;
        Ok((harness.id, kind))
    }

    /// The models that the machine offers for the harness.
    pub async fn delegation_models(
        self: &Arc<Self>,
        host: &str,
        profile: Option<&str>,
        (agent, kind): (&str, Kind),
        refresh: Option<bool>,
    ) -> Result<Vec<HarnessModel>, HandlerError> {
        let asked = AgentCatalogMessage {
            host: host.into(),
            models_for: Some(agent.into()),
            models_kind: Some(kind.to_wire()),
            profile_id: profile.map(ProfileID::new),
            refresh_models: refresh,
            ..AgentCatalogMessage::default()
        };
        let ctx = CancelCtx::background();
        let catalog: AgentCatalogResult = self.call(&ctx, asked).await?;
        Ok(catalog.models.unwrap_or_default())
    }

    async fn default_delegation_effort(
        self: &Arc<Self>,
        launch: &DelegationLaunch,
        agent: &str,
        kind: Kind,
        model: &str,
    ) -> &'static str {
        let options = self.facts_or_none(agent, kind).options;
        if !options.effort_pin {
            return "";
        }
        if !options.model_efforts {
            return DEFAULT_EFFORT;
        }
        if model.is_empty() {
            return "";
        }
        let profile = Some(accepted_profile(&launch.request)).filter(|id| !id.is_empty());
        let models = self.delegation_models(launch.host(), profile, (agent, kind), None);
        let models = models.await.unwrap_or_default();
        let takes_it = models.iter().any(|offered| {
            offered.id == model && offered.effort_levels.iter().any(|on| on == DEFAULT_EFFORT)
        });
        if takes_it { DEFAULT_EFFORT } else { "" }
    }

    /// Admits a start in the folder, with the live sessions that work in the same checkout.
    async fn admit_delegation_checkout(
        self: &Arc<Self>,
        session: &SessionID,
        host: &str,
        directory: &str,
        predecessor: &SessionID,
    ) -> Result<(Admission, Vec<Occupant>), HandlerError> {
        let mut target = Target {
            machine: host.into(),
            cwd: directory.into(),
            ..Target::default()
        };
        let mut candidates: BTreeMap<String, Vec<Occupant>> = BTreeMap::new();
        for other in self
            .store
            .across_profiles("checkout admission checks live sessions across all profiles")
            .sessions("")
            .await
        {
            let on = other.host.as_deref().unwrap_or_default();
            if other.id == *session
                || other.id == *predecessor
                || self.machine_for(on).id() != host
                || !self.session_live(other.id.as_str()).await
            {
                continue;
            }
            let dir = other.directory.into_unverified_string();
            let there = candidates.entry(dir.clone()).or_default();
            if there.is_empty() {
                target.directories.push(dir);
            }
            there.push(Occupant {
                session: other.id,
                profile: other.profile_id.into_inner(),
            });
        }
        let ctx = CancelCtx::background();
        let admission = self.admit_start(&ctx, session.as_str(), target).await?;
        let inspection = admission.inspection();
        let root = &inspection.repo_root;
        let same = inspection
            .directories
            .iter()
            .filter(|candidate| !root.is_empty() && candidate.repo_root == *root);
        let mut occupants: Vec<Occupant> = same
            .filter_map(|candidate| candidates.remove(&candidate.path))
            .flatten()
            .collect();
        occupants.sort_by(|a, b| a.session.cmp(&b.session));
        Ok((admission, occupants))
    }

    /// Makes the worktree, or takes the one that an earlier run of the operation made.
    async fn create_delegation_worktree(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        launch: &DelegationLaunch,
        request: &DelegateWorktreeRequest,
        record: &DelegationOperationRecord,
    ) -> Result<String, HandlerError> {
        let id = &record.operation.operation_id;
        let expected = &launch.inspection.worktree_path;
        self.note_delegation_progress(id, &format!("preparing worktree {expected}"), "", expected)
            .await
            .map_err(|err| format!("record delegated worktree preparation: {err}"))?;
        crashpoint::at("delegation-worktree-journaled").await;
        let token = match record.worktree_token.as_str() {
            "" => id.clone(),
            token => token.into(),
        };
        let owned = record.operation.worktree_path.as_deref();
        let owner = Some(DelegationWorktreeOwner {
            token: token.clone(),
            recovering: owned.is_some_and(|path| !path.is_empty()),
        });
        let host = launch.request.host.clone();
        let main_repo = request.repo.clone().unwrap_or_default();
        let (branch, path) = (request.branch.clone(), request.path.clone());
        let made: Result<WorktreeCreation, _> = match request.existing_branch.unwrap_or_default() {
            true => {
                let asked = CreateWorktreeFromBranchMessage {
                    host,
                    owner,
                    main_repo,
                    branch,
                    path,
                    ..CreateWorktreeFromBranchMessage::new()
                };
                self.call(ctx, asked).await
            }
            false => {
                let asked = CreateWorktreeMessage {
                    host,
                    owner,
                    main_repo,
                    branch,
                    path,
                    starting_from: request.starting_from.clone(),
                    ..CreateWorktreeMessage::new()
                };
                self.call(ctx, asked).await
            }
        };
        let made = made.map_err(|err| format!("create delegated worktree: {err}"))?;
        let path = made.path;
        if let Some(err) = made.error {
            let failed = format!("create delegated worktree: {err}");
            return Err(self.keep_failed_worktree(id, &path, failed).await);
        }
        let (now, changes) = (self.clock.wall(), &self.delegation.operations.changes);
        let owned = self
            .store
            .mark_delegation_worktree_owned(id, &path, &token, now, changes);
        if let Err(err) = owned.await {
            let failed = format!("record delegated worktree ownership: {err}");
            return Err(self.keep_failed_worktree(id, &path, failed).await);
        }
        crashpoint::at("delegation-worktree-owned").await;
        Ok(path)
    }

    /// Writes down where a worktree is that was made though its creation failed.
    async fn keep_failed_worktree(&self, id: &str, path: &str, failed: String) -> HandlerError {
        if path.is_empty() {
            return failed.into();
        }
        let progress = format!("worktree creation failed after creating {path}");
        let noted = self.note_delegation_progress(id, &progress, "", path).await;
        match noted {
            Ok(()) => failed.into(),
            Err(err) => format!("{failed}; record actual worktree path {path}: {err}").into(),
        }
    }

    async fn spawn_delegate(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        start: Start,
        worker: &Worker,
        terms: &RoleTerms,
        tending: Arc<Tending>,
    ) -> Result<attnd_base::sessions::session_profile::Placed, HandlerError> {
        let launch = tending.launch.clone();
        let prompt = self.delegated_seed_prompt(&launch, &start, &tending.seed_id, worker, terms);
        let prompt = prompt.await?;
        let mut priority = launch.request.priority;
        if launch.handover.is_some() {
            let before = &launch.previous_tender;
            let before = self
                .store
                .for_profile(&start.profile_id)
                .session_ledger_entry(before.as_str())
                .await;
            if before.is_some_and(|before| before.priority.unwrap_or_default()) {
                priority = Some(true);
            }
        }
        let given = |text: &str| Some(text.to_string()).filter(|text| !text.is_empty());
        let off_desktop = self.starts_workers(launch.source()).await;
        let placement = start.placement.filter(|_| !off_desktop);
        let msg = SpawnSessionMessage {
            id: start.session,
            cwd: start.admission.inspection().cwd.as_unverified_str().into(),
            profile_id: ProfileID::new(start.profile_id),
            agent: worker.agent.clone(),
            kind: Some(worker.kind.to_wire()),
            host: self.store.wire_host(launch.host()),
            cols: 80,
            rows: 24,
            label: Some(start.name),
            yolo_mode: launch.request.yolo_mode,
            priority,
            initial_prompt: Some(prompt),
            model: given(&worker.model),
            effort: given(&worker.effort),
            placement: placement.map(|placement| SessionPlacement {
                desktop_id: Some(placement.desktop_id),
                anchor_pane_id: Some(placement.anchor_pane_id),
                ..SessionPlacement::default()
            }),
            ..SpawnSessionMessage::new()
        };
        let policy = SpawnPolicy {
            install_workflow_skill: terms.install_workflow_skill,
            require_workflow_skill: terms.require_workflow_skill,
            before_terminal: Some(before_terminal(tending)),
            start: Some(start.admission),
            off_desktop,
            ..SpawnPolicy::default()
        };
        let placed = self
            .run_spawn_pipeline_protected(protection, msg, policy, None)
            .await?;
        self.finish_launch(&placed).await;
        Ok(placed)
    }

    /// Starts the agent of the operation, or finds the one that an earlier run started.
    pub async fn launch_delegate(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        mut launch: DelegationLaunch,
        record: &DelegationOperationRecord,
        resolved: Option<&Resolved>,
    ) -> Result<DelegateResult, LaunchFailure> {
        let ctx = protection.ctx();
        let operation_id = &*record.operation.operation_id;
        let session_id = &record.operation.session_id;
        let terms = match resolved {
            None => RoleTerms::default(),
            Some(resolved) => self.take_role(&mut launch, resolved).await?,
        };
        let handover = self.prepare_seed_handover(&launch, operation_id, session_id);
        let handover = handover.await?;
        if launch.brief.trim().is_empty() && handover.is_none() {
            return Err("a brief is required".into());
        }
        let existing = self
            .store
            .across_profiles("delegation launch checks for already-persisted worker session")
            .session(session_id.as_str())
            .await;
        let source = self.delegating_session(&launch, existing.is_some()).await?;
        if source.is_none() && existing.is_none() && launch.request.agent.is_none() {
            return Err("source inheritance is unavailable; choose an agent directly or through a configured role/fallback".into());
        }
        let caller = source.as_ref().or(existing.as_ref());
        let worker = self
            .resolve_worker(ctx, &launch, caller, existing.as_ref(), resolved.is_some())
            .await?;
        if handover.is_none()
            && !launch.is_new()
            && !self
                .sent_to_seed(operation_id, session_id.as_str(), &launch.seed_id)
                .await
        {
            self.check_seed_is_free(&launch).await?;
        }
        let launch = Arc::new(launch);
        let mut result = match existing {
            Some(existing) => {
                let tending = Tending {
                    d: self.clone(),
                    handover,
                    operation_id: operation_id.into(),
                    session: session_id.clone(),
                    seed_id: self.seed_of_delegate(&launch, session_id).await,
                    agent: worker.agent.clone(),
                    from_chief: !record.chief_session_id.is_empty(),
                    profile_id: existing.profile_id.to_string(),
                    checkout: Err(existing.directory.as_unverified_str().into()),
                    launch,
                };
                self.recover_delegate(protection, existing, record, &worker, &terms, tending)
                    .await?
            }
            None => {
                self.start_delegate(
                    protection,
                    (launch, handover),
                    source.as_ref(),
                    record,
                    &worker,
                    &terms,
                )
                .await?
            }
        };
        result.role = resolved.map(|resolved| resolved.role_name.clone());
        Ok(result)
    }

    /// Puts what the role settles in the request.
    async fn take_role(
        &self,
        launch: &mut DelegationLaunch,
        resolved: &Resolved,
    ) -> Result<RoleTerms, HandlerError> {
        let live = self.store.delegation_preferences().await?;
        let selection = &resolved.selection;
        let kind = selection.kind.clone().filter(|kind| !kind.is_empty());
        let request = &mut launch.request;
        request.agent = Some(selection.harness.clone());
        request.kind = Some(kind.unwrap_or(attn_protocol::SessionKind::Terminal));
        request.model = Some(selection.model.clone());
        request.effort = Some(selection.effort.clone());
        Ok(RoleTerms {
            guidance: delegation_execution_guidance(&resolved.role_name, &resolved.instructions),
            install_workflow_skill: live.workflow_skill_enabled,
            require_workflow_skill: resolved.builtin.is_some(),
        })
    }

    /// The session that delegates. None without one, and once it is gone when the delegate is there already.
    async fn delegating_session(
        &self,
        launch: &DelegationLaunch,
        started: bool,
    ) -> Result<Option<Session>, HandlerError> {
        let id = launch.source();
        if id.is_empty() {
            return Ok(None);
        }
        let Some(source) = self
            .store
            .across_profiles("delegation validates source session ownership across profiles")
            .session(id)
            .await
        else {
            return match started {
                true => Ok(None),
                false => Err(format!(
                    "source session {id} was not found; omit --source-session for a standalone launch"
                )
                .into()),
            };
        };
        let accepted = accepted_profile(&launch.request);
        if !accepted.is_empty() && source.profile_id.as_str() != accepted {
            let owner = self.store.get_profile(accepted).await?.name;
            let actual = self
                .store
                .get_profile(source.profile_id.as_str())
                .await?
                .name;
            return Err(source_moved(&owner, id, &actual).into());
        }
        Ok(Some(source))
    }

    async fn resolve_worker(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        launch: &DelegationLaunch,
        caller: Option<&Session>,
        started: Option<&Session>,
        by_role: bool,
    ) -> Result<Worker, HandlerError> {
        let request = &launch.request;
        let (agent, kind) = (
            request.agent.as_deref(),
            request
                .kind
                .as_ref()
                .map(attn_protocol::SessionKind::as_str),
        );
        let (named, kind) = delegation_harness(caller, agent, kind);
        if !named.is_empty() {
            self.await_harness(ctx, &named).await;
        }
        let (agent, kind) = self.resolve_delegation_agent(&named, &kind).await?;
        if attn_adapters::builtinfacts::has(&agent) {
            let ctx = CancelCtx::background();
            self.require_catalog_agent(&ctx, launch.host(), &agent, kind, "", true)
                .await?;
        }
        let choice = ModelChoice::from(&request.model);
        let named = choice.named().unwrap_or_default().to_string();
        let mut effort = to_lower(said(&request.effort)).trim().to_string();
        self.validate_harness_model_effort(&agent, kind, &named, &effort)?;
        if !by_role && request.effort.is_none() {
            let default = self.default_delegation_effort(launch, &agent, kind, &named);
            effort = default.await.into();
        }
        let recorded = match started {
            Some(session) => self.store.launch_intent(session.id.as_str()).await,
            None => None,
        };
        let recorded = recorded.map(|intent| intent.launched_model());
        let model = match recorded.filter(|model| !model.is_unknown()) {
            Some(recorded) => recorded,
            None => {
                let accepted = accepted_profile(request);
                let target = LaunchTarget {
                    host: launch.host().into(),
                    profile: match caller {
                        Some(caller) if accepted.is_empty() => caller.profile_id.to_string(),
                        _ => accepted.into(),
                    },
                    harness: agent.clone(),
                    kind,
                };
                self.launch_model(ctx, &target, choice).await?
            }
        };
        Ok(Worker {
            agent,
            kind,
            model: model.into(),
            effort,
        })
    }

    async fn check_seed_is_free(&self, launch: &DelegationLaunch) -> Result<(), HandlerError> {
        let (seed_id, source) = (launch.seed_id.trim(), launch.source());
        self.validate_dispatch_crown(seed_id, source).await?;
        if launch.request.assignment.kind != DelegateAssignmentKind::Seed {
            return Ok(());
        }
        let (seed, _) = self.read_seed(seed_id).await?;
        if source.is_empty() {
            return Ok(());
        }
        let party = self.party_of_session(source).await;
        if seed.tender.as_ref() == Some(&party) && self.session_active(source).await {
            return Err(format!(
                "seed {seed_id} is tended by the source session; use --handover to transfer it to another worker"
            )
            .into());
        }
        Ok(())
    }

    async fn session_active(&self, session: &str) -> bool {
        self.parties_now().await.holds(&Party::session(session))
    }

    async fn seed_of_delegate(&self, launch: &DelegationLaunch, session: &SessionID) -> String {
        let bound = match &launch.handover {
            Some(handover) => return handover.seed_id.trim().into(),
            None => self.dispatch_crown(session.as_str()).await,
        };
        bound.unwrap_or_else(|| launch.seed_id.trim().into())
    }

    /// Goes on with a delegate whose session is stored: its agent may run, or be on its way, or have to start again.
    async fn recover_delegate(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        mut existing: Session,
        record: &DelegationOperationRecord,
        worker: &Worker,
        terms: &RoleTerms,
        tending: Tending,
    ) -> Result<DelegateResult, LaunchFailure> {
        let ctx = protection.ctx();
        let launch = tending.launch.clone();
        let id = &tending.operation_id.clone();
        let session_id = &existing.id.clone();
        let name = said(&launch.request.label);
        if !name.is_empty() && existing.label != name {
            let renamed = self
                .store
                .for_profile(existing.profile_id.as_str())
                .update_session_label(session_id.as_str(), name, vec![])
                .await;
            if let Err(err) = renamed {
                self.logf(&format!("name the delegated session {session_id}: {err}"));
            }
            existing.label = name.into();
        }
        let unrecovered = |err: HandlerError| format!("recover delegated session runtime: {err}");
        pausepoint::at(pausepoints::DELEGATION_LAUNCH_RECOVERING).await;
        let survives = self
            .delegated_runtime_survives(ctx, session_id.as_str())
            .await;
        let survives = survives.map_err(unrecovered)?;
        let watches = self.sessions.launch_watches();
        let recovered = watches.take_recovered(session_id.as_str());
        let ended = recovered
            .as_ref()
            .is_some_and(|recovered| recovered.outcome().is_some());
        let seed_id = tending.seed_id.clone();
        let watch = if survives || ended {
            tending.bind().await?;
            let _lease = self.lock_session_lifecycle(session_id.as_str()).await;
            self.finish_started_launch(session_id.as_str()).await;
            recovered
        } else {
            let (profile, directory) =
                (&existing.profile_id, existing.directory.as_unverified_str());
            self.note_delegation_progress_or_log(
                id,
                "recovering delegated runtime",
                profile.as_str(),
                directory,
            )
            .await;
            let watch = watches.watch(session_id.as_str());
            let restarted = self.restart_delegate(protection, &existing, worker, terms, tending);
            if let Err(err) = restarted.await {
                watches.forget(session_id.as_str(), &watch);
                return Err(unrecovered(err).into());
            }
            Some(watch)
        };
        let worktree = match launch.worktree {
            Some(_) => existing.directory.as_unverified_str(),
            None => "",
        };
        self.note_delegation_progress_or_log(
            id,
            "recovered delegated session",
            existing.profile_id.as_str(),
            worktree,
        )
        .await;
        let created = record.worktree_owned;
        let mut result = self.completed_delegation_result(&existing, created).await;
        result.seed_id = seed_id;
        result.agent = worker.agent.clone();
        result.model = worker.model.clone();
        result.effort = worker.effort.clone();
        result.predecessor_session_id = predecessor(&launch);
        if let Some(watch) = watch {
            let turn = self
                .confirm_delegated_launch(ctx, id, session_id, &worker.agent, watch)
                .await?;
            (result.first_turn_at, result.first_turn_unconfirmed) = (turn.at, turn.unconfirmed);
        }
        Ok(result)
    }

    async fn restart_delegate(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        existing: &Session,
        worker: &Worker,
        terms: &RoleTerms,
        tending: Tending,
    ) -> Result<(), HandlerError> {
        let tending = Arc::new(tending);
        if self.is_session_launching(existing.id.as_str()).await {
            let resumed = self.resume_delegated_launch(protection, existing.id.as_str(), tending);
            return resumed.await;
        }
        let host = existing.host.as_deref().unwrap_or_default();
        let admission = self.admit_recorded_start(
            protection.ctx(),
            existing.id.as_str(),
            host,
            &existing.directory,
        );
        let seed_title = match tending.launch.seed_title.as_str() {
            "" => existing.label.clone(),
            title => title.into(),
        };
        let start = Start {
            session: existing.id.clone(),
            profile_id: existing.profile_id.to_string(),
            placement: None,
            admission: admission.await?,
            name: existing.label.clone(),
            seed_title,
        };
        self.spawn_delegate(protection, start, worker, terms, tending)
            .await
            .map(|_| ())
    }

    async fn resume_delegated_launch(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        session: &str,
        tending: Arc<Tending>,
    ) -> Result<(), HandlerError> {
        let (_, request) = self.stored_launch_request(session).await?;
        let Some(run) = self.try_resume_launch(session).await else {
            return Err(format!("the launch of session {session} is already running").into());
        };
        let (msg, policy) = request.resumed();
        let policy = SpawnPolicy {
            off_desktop: self.starts_workers(tending.launch.source()).await,
            before_terminal: Some(before_terminal(tending)),
            ..policy
        };
        let placed = self
            .run_spawn_pipeline_protected(protection, msg, policy, Some(run))
            .await?;
        self.finish_launch(&placed).await;
        Ok(())
    }

    async fn start_delegate(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        (launch, handover): (Arc<DelegationLaunch>, Option<Handover>),
        source: Option<&Session>,
        record: &DelegationOperationRecord,
        worker: &Worker,
        terms: &RoleTerms,
    ) -> Result<DelegateResult, LaunchFailure> {
        let ctx = protection.ctx();
        let id = &*record.operation.operation_id;
        let session_id = &record.operation.session_id;
        let request = &launch.request;
        let accepted = accepted_profile(request);
        let (profile, placement) = self
            .delegation_destination(source, said(&request.desktop), accepted)
            .await?;
        let mut name = said(&request.label).to_string();
        if !name.is_empty() {
            self.validate_delegation_name(&name, &placement).await?;
        }
        let mut directory = launch.inspection.cwd.as_unverified_str().to_string();
        let mut worktree = String::new();
        if let Some(asked) = &launch.worktree {
            worktree = self
                .create_delegation_worktree(ctx, &launch, asked, record)
                .await?;
            directory = filepath::join(&[&worktree, &launch.inspection.repository_subdir]);
        }
        let watches = self.sessions.launch_watches();
        let seed_id = match &launch.handover {
            Some(handover) => handover.seed_id.trim().to_string(),
            None => launch.seed_id.trim().to_string(),
        };
        let before = predecessor(&launch).unwrap_or_default();
        let (placed, watch) = {
            let _checkouts = self.delegation.checkouts.lock().await;
            let host = launch.host();
            let (admission, occupants) = self
                .admit_delegation_checkout(session_id, host, &directory, &before)
                .await?;
            let inspection = admission.inspection();
            if !occupants.is_empty() && !request.allow_worktree_reuse.unwrap_or_default() {
                let profile = accepted_profile(request);
                let (root, by) = (
                    &inspection.repo_root,
                    occupants_as_seen_in(profile, &occupants),
                );
                return Err(format!(
                    "checkout {root} is used by {by}; pass --allow-worktree-reuse only when sharing it is intentional"
                )
                .into());
            }
            if name.is_empty() {
                let (title, cwd) = (&launch.seed_title, inspection.cwd.as_unverified_str());
                name = self.derived_delegation_name(title, cwd, &placement).await?;
            }
            let tending = Tending {
                d: self.clone(),
                handover,
                operation_id: id.into(),
                session: session_id.clone(),
                seed_id: seed_id.clone(),
                agent: worker.agent.clone(),
                from_chief: !record.chief_session_id.is_empty(),
                profile_id: profile.id.to_string(),
                checkout: Ok(self.delegation_execution(
                    session_id.as_str(),
                    host,
                    &worker.agent,
                    inspection,
                )),
                launch: launch.clone(),
            };
            self.note_delegation_progress(
                id,
                "assembling the session",
                profile.id.as_str(),
                &worktree,
            )
            .await?;
            let watch = watches.watch(session_id.as_str());
            pausepoint::at(pausepoints::DELEGATION_SPAWNING).await;
            let start = Start {
                session: session_id.clone(),
                profile_id: profile.id.to_string(),
                placement: Some(placement),
                admission,
                seed_title: match launch.seed_title.as_str() {
                    "" => name.clone(),
                    title => title.into(),
                },
                name,
            };
            let placed = self.spawn_delegate(protection, start, worker, terms, Arc::new(tending));
            match placed.await {
                Ok(placed) => (placed, watch),
                Err(err) => {
                    watches.forget(session_id.as_str(), &watch);
                    return Err(format!("spawn delegated session: {err}").into());
                }
            }
        };
        let Some(session) = self
            .store
            .for_profile(profile.id.as_str())
            .session(session_id.as_str())
            .await
        else {
            return Err("delegated session was not persisted".into());
        };
        self.note_delegation_progress_or_log(
            id,
            "delegated session bound",
            profile.id.as_str(),
            &worktree,
        )
        .await;
        let placed_at = |at: String| (!placed.pane_id.is_empty()).then_some(at);
        let created = !worktree.is_empty();
        let turn = self
            .confirm_delegated_launch(ctx, id, session_id, &worker.agent, watch)
            .await?;
        Ok(DelegateResult {
            seed_id,
            session_id: session.id,
            profile_id: Some(profile.id),
            directory: session.directory.into_unverified_string(),
            checkout: if created { CREATED } else { REUSED }.into(),
            worktree_created: created.then_some(true),
            agent: worker.agent.clone(),
            model: worker.model.clone(),
            effort: worker.effort.clone(),
            desktop_id: placed_at(placed.desktop_id.clone()),
            pane_id: placed_at(placed.pane_id.clone()),
            predecessor_session_id: predecessor(&launch),
            branch: Some(said(&session.branch).to_string()).filter(|branch| !branch.is_empty()),
            first_turn_at: turn.at,
            first_turn_unconfirmed: turn.unconfirmed,
            ..DelegateResult::default()
        })
    }

    /// Whether the delegate's agent runs on after a restart of the daemon.
    pub async fn delegated_runtime_survives(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
    ) -> Result<bool, HandlerError> {
        let stored = self
            .store
            .across_profiles("delegation runtime survival check loads session by id")
            .session(session)
            .await;
        let chat = stored
            .as_ref()
            .is_some_and(|session| session.kind == attn_protocol::SessionKind::Chat);
        let host = stored.and_then(|stored| stored.host).unwrap_or_default();
        if chat || host.is_empty() && !self.is_session_launching(session).await {
            return Ok(self.session_live(session).await);
        }
        for terminal in self.terminals.of(session) {
            if self
                .launched_terminal_running(ctx, session, &terminal)
                .await?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The profile of a delegate and where it is shown: beside the session that asks, unless a desktop is named.
    pub async fn delegation_destination(
        &self,
        source: Option<&Session>,
        desktop: &str,
        requested: &str,
    ) -> Result<(Profile, LaunchPlacement), HandlerError> {
        let requested = requested.trim();
        let (profile, beside) = match source {
            None => {
                let requested = ProfileRef::new(requested);
                let profile = self.resolve_garden_profile("", &requested, "").await;
                let profile = profile.map_err(|err| {
                    format!("resolve the profile for a delegation without a source session: {err}")
                })?;
                (profile, None)
            }
            Some(source) => {
                let id = source.id.as_str();
                let profile = self.live_launch_profile(source.profile_id.as_str()).await;
                let profile = profile.map_err(|err| format!("source session {id}: {err}"))?;
                if !requested.is_empty() && requested != profile.id.as_str() {
                    let owner = self.store.get_profile(requested).await;
                    let owner = owner.map(|owner| owner.name).unwrap_or_default();
                    return Err(source_moved(&owner, id, &profile.name).into());
                }
                if self.starts_workers(id).await {
                    return Ok((profile, LaunchPlacement::nowhere()));
                }
                let beside = self.placement_beside(id).await;
                let beside = beside.map(|beside| LaunchPlacement {
                    desktop_id: beside.desktop_id,
                    anchor_pane_id: beside.pane_id,
                    ..LaunchPlacement::vertical()
                });
                (profile, beside)
            }
        };
        let on = |desktop_id: String| LaunchPlacement {
            desktop_id,
            ..LaunchPlacement::vertical()
        };
        if desktop.trim().is_empty() {
            let placement = match beside {
                Some(beside) => beside,
                None => on(self.store.launch_desktop(profile.id.as_str(), "").await?.id),
            };
            return Ok((profile, placement));
        }
        let target = self.resolve_desktop_target(&profile, desktop).await;
        let target = target.map_err(|err| format!("--desktop: {err}"))?;
        let placement = beside.filter(|beside| beside.desktop_id == target);
        Ok((profile, placement.unwrap_or_else(|| on(target))))
    }

    pub async fn completed_delegation_result(
        &self,
        session: &Session,
        worktree_created: bool,
    ) -> DelegateResult {
        let placement = self
            .store
            .for_profile(session.profile_id.as_str())
            .session_placement(session.id.as_str())
            .await;
        let placement = placement.ok().flatten();
        let (desktop_id, pane_id) = placement
            .map(|placement| (placement.desktop_id, placement.pane_id))
            .unzip();
        DelegateResult {
            session_id: session.id.clone(),
            profile_id: Some(session.profile_id.clone()),
            directory: session.directory.as_unverified_str().into(),
            checkout: if worktree_created { CREATED } else { REUSED }.into(),
            worktree_created: worktree_created.then_some(true),
            agent: session.agent.clone(),
            branch: Some(said(&session.branch).to_string()).filter(|branch| !branch.is_empty()),
            desktop_id,
            pane_id,
            ..DelegateResult::default()
        }
    }

    async fn delegated_seed_prompt(
        &self,
        launch: &DelegationLaunch,
        start: &Start,
        seed_id: &str,
        worker: &Worker,
        terms: &RoleTerms,
    ) -> Result<String, HandlerError> {
        let checks = self.seed_check_ids(&start.profile_id, seed_id).await?;
        let tools = self.carries_agent_tools(&worker.agent, worker.kind).await;
        let bot = self.bot_it_starts_workers_for(launch.source()).await;
        let (bot, folder) = match &bot {
            Some(bot) => (&*bot.name, self.bot_folder(bot).await),
            None => Default::default(),
        };
        let values = [
            ("seed_id", seed_id),
            ("seed_title", &start.seed_title),
            ("check_ids", &checks),
            ("agent_tools", if tools { "true" } else { "false" }),
            ("bot", bot),
            ("folder", &folder),
        ];
        let mut opening = render_text("delegation", "brief", &values);
        if !terms.guidance.is_empty() {
            opening = delegation_opening_with_guidance(&opening, &terms.guidance);
        }
        if seed_id.is_empty() {
            return Ok(opening);
        }
        let (seed, _) = self.read_seed(seed_id).await?;
        let stored = seed.authorization.unwrap_or_default();
        let asked = launch.authorization();
        let (words, by) = match !asked.is_empty() && stored.text.trim() != asked {
            true => (asked, launch.by.clone()),
            false => (&*stored.text, stored.set_by.clone()),
        };
        if words.trim().is_empty() {
            return Ok(opening);
        }
        let by = self.authorization_setter_name(by.as_ref()).await;
        let values = [("authorization", words), ("set_by", &by)];
        let line = render_text("delegation", "authorization", &values);
        Ok(format!("{opening}\n\n{line}"))
    }
}

fn source_moved(owner: &str, source: &str, actual: &str) -> String {
    format!(
        "delegation was accepted in profile {}; source session {source} belongs to profile {} now",
        quote(owner),
        quote(actual)
    )
}

/// The live session that held the seed before a handover.
fn predecessor(launch: &DelegationLaunch) -> Option<SessionID> {
    let before = launch.previous_tender.as_str().trim();
    (launch.handover.is_some() && !before.is_empty()).then(|| SessionID::new(before))
}

fn before_terminal(tending: Arc<Tending>) -> attnd_base::sessions::spawn_pipeline::BeforeTerminal {
    Arc::new(move || {
        let tending = tending.clone();
        Box::pin(async move { tending.bind().await })
    })
}
