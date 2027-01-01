//! How a session starts: the checks, the plan with its harness, and the start on its machine.

use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::refuse;
use attn_foundation::launchcontract::ApprovalRoute;
use attn_foundation::launchmodel::LaunchModel;
use attn_foundation::setting;
use attn_git::worktree_maintenance::{CleanupProtection, ForegroundProtection};
use attn_harness::Error;
use attn_harness::harness::{
    AdapterFacts, ConversationRef, Kind, LaunchConversation, LaunchRequest, Lifetime, Planned,
    Reason, Recovery, Request,
};
use attn_protocol::go_values::REFUSAL_WRONG_STATE;
use attn_protocol::{
    AgentLaunchCloseMessage, ChatPermissionMode, ChatStartMessage, Session, SessionID, SessionKind,
    SessionState, SpawnSessionMessage, TerminalShellMessage, TerminalShellResult,
    TerminalStartMessage,
};
use attn_rt::bus::Event;
use attn_rt::golang::text::{equal_fold, to_lower};
use attn_rt::golang::{quote, rfc3339_nano};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, CtxError, pausepoint};
use attn_session_monitor::agent_launch::AgentLaunch;
use attn_session_monitor::session_lifecycle::{LaunchRun, SessionPhase};
use attn_store::{Kind as StoreKind, StoreError, default_session_label};
use attn_terminals::ptybackend::SpawnOptions;

use crate::approval_route::{apply_approval_route, launch_intent_of, recorded_approval_route};
use crate::prelude::*;
use crate::session_profile::{check_chat_sign_in_placement, check_move_check_placement};
use attnd_base::crew::failed;
use attnd_base::daemon::ephemeral_fact::EphemeralFact;
use attnd_base::daemon::facts::{
    BOT_CHANGED, SESSION_LAUNCH_CHANGED, SESSION_REGISTERED, SESSION_REREGISTERED,
};
use attnd_base::daemon::route::Nothing;
use attnd_base::pausepoints;
use attnd_base::sessions::launch_request::LaunchRequest as StoredRequest;
use attnd_base::sessions::session_profile::{LaunchCompletion, LaunchPlacement, Placed};
use attnd_base::sessions::spawn_pipeline::{SpawnPolicy, SpawnRequest, deref};
use attnd_base::terminals::terminal_start::{MachineLaunch, with_lifecycle_id};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::terminals::pty_size_owner::PtySize;

const AGENT_SHELL: &str = "shell";

const MAX_PTY_DIM_VALUE: i64 = 65535;

const SPAWN_PREPARE_LIMIT: Duration = Duration::from_secs(30);

const SPAWN_PREPARE_TIMER: &str = "spawn-prepare";

const ACTIVITY_START_CURSOR: &str = "start";

pub struct SpawnPlan {
    options: SpawnOptions,
    planned: Planned,
    agent: Option<AgentLaunch>,
}

pub enum Prepared {
    Run(Box<SpawnRequest>),
    /// The session that has the conversation open already, which is shown instead.
    ShowHolder(String, Box<SpawnRequest>),
    /// The session where the ask's command block runs already.
    ShowRunning(String),
}

fn already_open(req: &SpawnRequest, holder: &str) -> Error {
    let conversation = deref(&req.msg.resume_session_id);
    format!("conversation {conversation} is already open in session {holder}").into()
}

/// What the failure of a launch is settled by.
#[derive(Clone)]
struct Failing {
    id: String,
    user_started: bool,
    resumes_launch: bool,
}

pub fn names_home(cwd: &str) -> bool {
    let cwd = cwd.trim();
    cwd == "~" || cwd.starts_with("~/")
}

pub fn expand_home(cwd: &str, home: &str) -> String {
    match cwd.trim().strip_prefix('~') {
        Some(rest) if names_home(cwd) && !home.is_empty() => {
            attn_rt::golang::filepath::join(&[home, rest])
        }
        _ => cwd.into(),
    }
}

fn check_geometry(cols: i64, rows: i64) -> Result<(), Error> {
    let valid = 1..=MAX_PTY_DIM_VALUE;
    match valid.contains(&cols) && valid.contains(&rows) {
        true => Ok(()),
        false => Err(format!(
            "invalid terminal size cols={cols} rows={rows} (expected 1..{MAX_PTY_DIM_VALUE})"
        )
        .into()),
    }
}

fn check_launch_worktree(msg: &SpawnSessionMessage, starts_new_session: bool) -> Result<(), Error> {
    let Some(worktree) = &msg.worktree else {
        return Ok(());
    };
    let refusal = if !starts_new_session {
        format!(
            "session {} already exists; a worktree starts only a new session",
            msg.id
        )
    } else if worktree.branch.trim().is_empty() {
        "the worktree names no branch".into()
    } else if worktree.existing.unwrap_or_default() && !deref(&worktree.starting_from).is_empty() {
        "a worktree that checks out an existing branch takes no starting_from".into()
    } else {
        return Ok(());
    };
    Err(refusal.into())
}

#[derive(Debug)]
struct JoinedError {
    first: Error,
    cleanup: String,
}

impl std::fmt::Display for JoinedError {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(to, "{}\n{}", self.first, self.cleanup)
    }
}

impl std::error::Error for JoinedError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&*self.first)
    }
}

fn join_errors(first: Error, cleanup: Result<(), Error>) -> Error {
    match cleanup {
        Ok(()) => first,
        Err(cleanup) => JoinedError {
            first,
            cleanup: cleanup.to_string(),
        }
        .into(),
    }
}

#[methods]
impl SpawnRequest {
    pub fn chosen_label(&self) -> &str {
        deref(&self.msg.label)
    }

    pub fn discards_session_on_failure(&self) -> bool {
        self.existing.is_none() && !self.recorded
    }

    /// Whether the session is stored and shown before its steps run.
    pub fn places_first(&self) -> bool {
        self.existing.is_none()
            && !self.adds_terminal
            && !self.placement.as_ref().is_some_and(LaunchPlacement::holds)
    }

    pub fn stored(&self) -> StoredRequest {
        let policy = &self.policy;
        StoredRequest {
            spawn: self.msg.clone(),
            policy: attnd_base::sessions::launch_request::LaunchPolicy {
                command: policy.command.clone(),
                install_workflow_skill: policy.install_workflow_skill,
                require_workflow_skill: policy.require_workflow_skill,
                parent_session_id: policy.parent_session_id.clone(),
                opened_by_agent: policy.opened_by_agent.clone(),
                unattended_launch: policy.unattended_launch.clone(),
                approval_route: policy.approval_route.clone(),
                preserve_approval_route: policy.preserve_approval_route,
                user_started: policy.user_started,
                starts_launching: policy.starts_launching,
                recorded_model: policy.recorded_model.clone(),
            },
            worktree: self.worktree.clone(),
            resolved_cwd: self.resolved_cwd.clone(),
        }
    }

    fn failing(&self) -> Failing {
        Failing {
            id: self.msg.id.as_str().to_owned(),
            user_started: self.policy.user_started,
            resumes_launch: self.policy.resumes_launch,
        }
    }
}

#[methods]
impl Daemon {
    async fn spawn_kind(&self, msg: &SpawnSessionMessage, is_shell: bool) -> Result<Kind, Error> {
        let asked = msg.kind.as_ref().map_or("", SessionKind::as_str);
        if is_shell && asked == Kind::Chat.as_str() {
            return Err("a shell runs only in a terminal session".into());
        }
        let Some(session) = self
            .store
            .across_profiles("check existing session kind during spawn validation")
            .session(msg.id.as_str())
            .await
        else {
            let agent = quote(&msg.agent);
            return match asked {
                "" => Ok(Kind::default()),
                _ => Kind::read(asked).ok_or_else(|| {
                    format!("agent {agent} does not run in a {asked} session").into()
                }),
            };
        };
        if !asked.is_empty() && asked != session.kind.as_str() {
            return Err(format!(
                "session {} is a {} session; a launch cannot make it a {asked} session",
                msg.id, session.kind
            )
            .into());
        }
        Ok(Kind::from_wire(&session.kind).unwrap_or_default())
    }

    /// Whether the start shows a session, whose conversation runs in a server, in one more terminal.
    async fn adds_terminal(&self, msg: &SpawnSessionMessage, policy: &SpawnPolicy) -> bool {
        let conversation = self.server_conversation(msg.id.as_str()).await;
        !policy.from_ledger
            && !conversation.is_empty()
            && deref(&msg.resume_session_id) == conversation
            && self
                .store
                .across_profiles("check whether existing session is open when adding terminal")
                .session(msg.id.as_str())
                .await
                .is_some()
    }

    async fn validate_spawn_prelock(
        self: &Arc<Self>,
        mut msg: SpawnSessionMessage,
        policy: SpawnPolicy,
    ) -> Result<SpawnRequest, Error> {
        self.take_new_chat_default(&mut msg).await;
        let agent = to_lower(&msg.agent).trim().to_string();
        if agent.is_empty() {
            let choices = self.harness_choices().await;
            return Err(format!("spawn_session names no agent: name {choices}").into());
        }
        let is_open = self
            .store
            .across_profiles("check whether spawn target session is open")
            .session(msg.id.as_str())
            .await
            .is_some();
        let starts_session = policy.from_ledger || policy.resumes_launch || !is_open;
        let is_shell = agent == AGENT_SHELL;
        let harness = self.harnesses().find(&agent);
        let from_plugin = harness.as_ref().is_ok_and(|found| !found.owner.is_empty());
        let kind = self.spawn_kind(&msg, is_shell).await?;
        if from_plugin && kind != Kind::Terminal {
            return Err(format!("agent {} does not run in a {kind} session", quote(&agent)).into());
        }
        let conversation = deref(&msg.resume_session_id).to_string();
        let starts_new = starts_session && !policy.resumes_launch && conversation.is_empty();
        if !from_plugin && !is_shell {
            if starts_session && harness.is_ok() {
                self.adapter(&agent, kind)?;
            }
            if harness.is_err() || starts_new && !self.offered(&agent, kind).await {
                return Err(format!("agent {} is not available", quote(&agent)).into());
            }
        }
        let ask_command = self.prepare_ask_command(&mut msg).await?;
        if !deref(&msg.host).is_empty() {
            let place = self.read_machine(deref(&msg.host)).await?;
            msg.host = self.store.wire_host(place.id());
        }
        if let Some(host) = msg.host.as_deref().filter(|host| !host.is_empty()) {
            let for_crew = policy.launch_placement.as_ref();
            if for_crew.is_some_and(|placement| placement.kind == "crew")
                || self.crew_bound_sessions().await.contains(&msg.id)
            {
                return Err(format!(
                    "outpost limit: the chief and crew run only at the home, not on {host}"
                )
                .into());
            }
            if !self.role.active() {
                return Err(match self.role.idle_reason() {
                    Some(idle) => refuse(REFUSAL_WRONG_STATE, idle).into(),
                    None => format!(
                        "this machine is an outpost; start a terminal on {host} from its home"
                    )
                    .into(),
                });
            }
        }
        check_launch_worktree(&msg, starts_session && !policy.from_ledger)?;
        let initial_prompt = deref(&msg.initial_prompt).to_string();
        let prompted = !initial_prompt.trim().is_empty();
        if is_shell && prompted {
            return Err("shell sessions do not accept an initial prompt".into());
        }
        let command = deref(&msg.command);
        if !is_shell && !(command.is_empty() && deref(&msg.typed).is_empty()) {
            return Err(format!("only shells take typed text, not {agent}").into());
        }
        if !command.is_empty() {
            self.require_command_marks(deref(&msg.host)).await?;
        }
        let asked = Request {
            initial_prompt: prompted,
            model: !is_shell && !deref(&msg.model).trim().is_empty(),
            effort: !is_shell && !deref(&msg.effort).trim().is_empty(),
            ..Request::default()
        };
        if asked != Request::default() {
            let facts = self.facts_or_none(&agent, kind);
            self.harnesses().find(&agent)?.accept(&facts, &asked)?;
        }
        if !conversation.is_empty()
            && from_plugin
            && !self.facts_or_none(&agent, kind).options.resume
        {
            return Err(format!(
                "agent {} cannot pick up conversation {conversation}: its driver does not support resume",
                quote(&agent)
            )
            .into());
        }
        let profile = self.live_launch_profile(msg.profile_id.as_str()).await?;
        if policy.only_if_hidden
            && self
                .store
                .across_profiles("check whether hidden session is still open before spawn")
                .session(msg.id.as_str())
                .await
                .is_none()
        {
            return Err(self.session_closed(&format!("show session {}", msg.id)));
        }
        let adds_terminal = self.adds_terminal(&msg, &policy).await;
        let mut placement = msg.placement.as_ref().map(LaunchPlacement::requested);
        if policy.launch_placement.is_some() || placement.is_none() {
            let placed = !adds_terminal
                && self
                    .store
                    .across_profiles("check existing session placement before spawn")
                    .session_placement(msg.id.as_str())
                    .await?
                    .is_some();
            if !placed {
                placement = Some(match policy.launch_placement.clone() {
                    Some(given) => given,
                    None => LaunchPlacement {
                        off_desktop: policy.off_desktop
                            || !policy.only_if_hidden
                                && self.works_without_tile(msg.id.as_str()).await,
                        ..LaunchPlacement::vertical()
                    },
                });
            }
        }
        if let Some(placement) = &mut placement {
            placement.focus = policy.user_started;
            placement.adds_terminal = adds_terminal;
        }
        let signs_in = msg.placement.as_ref();
        let signs_in = signs_in.is_some_and(|asked| asked.chat_sign_in.is_some());
        match &placement {
            Some(placement) if signs_in => check_chat_sign_in_placement(placement, is_shell)?,
            Some(placement) if !placement.move_check.is_empty() => {
                check_move_check_placement(placement, is_shell, deref(&msg.host))?;
            }
            Some(placement) if !placement.ask_id.is_empty() => {
                self.check_ask_placement(&profile, placement, is_shell)
                    .await?;
            }
            placement => {
                self.check_launch_placement(&profile, placement.as_ref())
                    .await?;
            }
        }
        Ok(SpawnRequest {
            cwd: msg.cwd.clone(),
            msg,
            policy,
            model: None,
            agent,
            from_plugin,
            is_shell,
            kind,
            initial_prompt,
            profile,
            placement,
            placed: Placed::default(),
            existing: None,
            resolved_cwd: String::new(),
            started_at: self.clock.wall(),
            resume_session_id: conversation,
            parent_session_id: String::new(),
            lifetime: Lifetime::InTerminal,
            terminal: String::new(),
            adds_terminal,
            starts_new,
            recorded: false,
            steps: Vec::new(),
            repository: None,
            worktree: None,
            lease: None,
            ask_command,
        })
    }

    fn session_closed(&self, doing: &str) -> Error {
        StoreError::of(StoreKind::SessionClosed, "session is closed")
            .context(doing)
            .into()
    }

    async fn check_existing_session_membership(&self, req: &SpawnRequest) -> Result<(), Error> {
        let Some(existing) = &req.existing else {
            return Ok(());
        };
        let (id, profile) = (&existing.id, &existing.profile_id);
        if !profile.is_empty() && *profile != req.profile.id {
            return Err(format!(
                "session {id} belongs to profile {profile}, not {}; profile ownership cannot change",
                req.profile.id
            )
            .into());
        }
        if req.placement.is_none() || req.adds_terminal {
            return Ok(());
        }
        let placement = self
            .store
            .across_profiles("check whether existing session is already placed")
            .session_placement(id.as_str())
            .await;
        let placement =
            placement.map_err(|err| err.context(format!("read the placement of session {id}")))?;
        match placement {
            None => Ok(()),
            Some(placed) => Err(format!(
                "session {id} is already placed in pane {} of desktop {}",
                placed.pane_id, placed.desktop_id
            )
            .into()),
        }
    }

    async fn normalize_spawn_request(
        self: &Arc<Self>,
        req: &mut SpawnRequest,
    ) -> Result<(), Error> {
        let id = req.msg.id.clone();
        req.started_at = self.clock.wall();
        req.existing = self
            .store
            .across_profiles("load existing session to verify profile ownership during spawn")
            .session(id.as_str())
            .await;
        if req.adds_terminal {
            if req.existing.is_none() {
                return Err(self.session_closed(&format!("session {id}")));
            }
            let closing = self
                .store
                .session_close_intentional_checked(id.as_str())
                .await;
            if closing.map_err(|err| err.context(format!("check teardown of session {id}")))? {
                return Err(format!("session {id} is closing").into());
            }
        }
        if let Some(existing) = &req.existing {
            req.msg.host = existing.host.clone();
        }
        req.cwd = req.msg.cwd.clone();
        if names_home(&req.cwd) && req.host().is_empty() {
            let shell = self.terminal_shell("").await?;
            req.cwd = expand_home(&req.cwd, &shell.home);
        }
        if let Some(start) = &req.policy.start {
            let directory = self.admitted_directory(start, id.as_str(), req.host());
            req.cwd =
                directory.map_err(|err| failed(&format!("start session {id}"), err.into()))?;
        }
        check_geometry(req.msg.cols, req.msg.rows)?;
        req.resume_session_id = deref(&req.msg.resume_session_id).into();
        self.check_existing_session_membership(req).await?;
        req.parent_session_id = self.resolve_spawn_parent(req).await;
        if !req.policy.parent_session_id.is_empty() && req.is_shell {
            req.parent_session_id = req.policy.parent_session_id.clone();
        }
        if req.parent_session_id.is_empty()
            && let Some(existing) = &req.existing
        {
            req.parent_session_id = existing
                .parent_session_id
                .as_ref()
                .map_or("", SessionID::as_str)
                .trim()
                .into();
        }
        if req.policy.resumes_launch {
            req.existing = None;
        }
        Ok(())
    }

    /// The shell and the home folder on the machine.
    pub async fn terminal_shell(
        self: &Arc<Self>,
        host: &str,
    ) -> Result<TerminalShellResult, PartError> {
        let asked = TerminalShellMessage {
            host: host.into(),
            ..TerminalShellMessage::default()
        };
        self.call(&CancelCtx::background(), asked).await
    }

    async fn resolve_spawn_parent(&self, req: &SpawnRequest) -> String {
        let Some(placement) = req.placement.as_ref().filter(|_| req.is_shell) else {
            return String::new();
        };
        let from = req
            .msg
            .spawned_from
            .as_ref()
            .map_or("", SessionID::as_str)
            .trim();
        let Some(parent) = self.satellite_parent_of(from).await else {
            return String::new();
        };
        let beside = self
            .store
            .for_profile(req.profile.id.as_str())
            .session_placement(&parent)
            .await
            .ok()
            .flatten();
        let beside =
            beside.filter(|beside| beside.desktop_id == placement.target_desktop(&req.profile));
        beside.map(|_| parent).unwrap_or_default()
    }

    /// The agent that a shell started from the session belongs to.
    pub async fn satellite_parent_of(&self, base: &str) -> Option<String> {
        let store = self
            .store
            .across_profiles("resolve satellite parent session by id");
        let base = store.session(base).await?;
        let parent = match base.agent == AGENT_SHELL {
            true => base
                .parent_session_id
                .as_ref()
                .map_or("", SessionID::as_str)
                .trim()
                .to_string(),
            false => base.id.into_inner(),
        };
        store
            .session(&parent)
            .await
            .map(|parent| parent.id.into_inner())
    }

    pub async fn resume_target(&self, agent: &str, session: &str, requested: &str) -> String {
        let requested = requested.trim();
        let facts = self.facts_or_none(agent, self.kind_of(session).await);
        if !facts.options.resume {
            return requested.into();
        }
        let stored = self.store.resume_session_id(session).await;
        let stored = stored.trim();
        match !stored.is_empty() && (requested.is_empty() || requested == session) {
            true => stored.into(),
            false => requested.into(),
        }
    }

    async fn known_and_ready(
        self: &Arc<Self>,
        req: &SpawnRequest,
        restore: bool,
    ) -> Result<(bool, bool), Error> {
        let answer = self
            .placed_conversation_readiness(
                req.msg.id.as_str(),
                req.host(),
                &req.agent,
                req.kind,
                req.profile.id.as_str(),
                &req.resume_session_id,
                restore,
            )
            .await?;
        Ok((answer.known, answer.ready))
    }

    async fn resolve_resumed_conversation(
        self: &Arc<Self>,
        req: &mut SpawnRequest,
        facts: &AdapterFacts,
    ) -> Result<(), Error> {
        let id = req.msg.id.clone();
        if facts.options.picker
            && req.msg.resume_picker.unwrap_or_default()
            && !req.resume_session_id.is_empty()
            && !self.known_and_ready(req, true).await?.1
        {
            self.logf(&format!("spawn: explicit resume target {} for session {id} is not resumable; using resume picker", req.resume_session_id));
            req.resume_session_id.clear();
        }
        if req.existing.is_some() && !req.is_shell {
            let requested = &req.resume_session_id;
            req.resume_session_id = self.resume_target(&req.agent, id.as_str(), requested).await;
            self.held_in_other_kind(id.as_str(), req.kind.as_str(), &req.resume_session_id)
                .await?;
            if !req.from_plugin {
                let (known, _) = self.known_and_ready(req, false).await?;
                if !known
                    && self
                        .terminals
                        .of(id.as_str())
                        .contains(&req.resume_session_id)
                {
                    self.logf(&format!("spawn: self-resume target {} has no transcript yet; fresh-spawning instead", req.resume_session_id));
                    req.resume_session_id.clear();
                }
            }
        }
        if !req.from_plugin
            && !req.resume_session_id.is_empty()
            && !self.known_and_ready(req, true).await?.1
        {
            return Err(format!(
                "conversation {} could not be prepared for resume; check the daemon log",
                req.resume_session_id
            )
            .into());
        }
        Ok(())
    }

    async fn resolve_spawn_intent(
        self: &Arc<Self>,
        req: &mut SpawnRequest,
    ) -> Result<SpawnPlan, Error> {
        let facts = match req.is_shell {
            true => AdapterFacts::default(),
            false => self.adapter(&req.agent, req.kind)?.facts(),
        };
        self.resolve_resumed_conversation(req, &facts).await?;
        match self.plan_spawn(req, &facts).await {
            Ok(plan) => Ok(plan),
            Err(err) => {
                self.rollback_plan(req.msg.id.as_str(), None).await;
                Err(err)
            }
        }
    }

    async fn plan_spawn(
        self: &Arc<Self>,
        req: &mut SpawnRequest,
        facts: &AdapterFacts,
    ) -> Result<SpawnPlan, Error> {
        let (msg, policy) = (&req.msg, &req.policy);
        let given = |field: &Option<String>| deref(field).trim().to_string();
        let mut options = SpawnOptions {
            cwd: req.cwd.clone(),
            agent: req.agent.clone(),
            label: self.spawn_shown_label(req).await,
            cols: msg.cols as u16,
            rows: msg.rows as u16,
            resume_session_id: req.resume_session_id.clone(),
            resume_picker: msg.resume_picker.unwrap_or_default(),
            yolo_mode: !req.chat() && msg.yolo_mode.unwrap_or_default(),
            theme: self.terminals.theme(),
            executable: given(&msg.executable),
            auto_approve: facts.options.auto_approve && self.on(&setting::AUTO_APPROVE_ENABLED),
            model: req.model.clone().unwrap_or_default(),
            effort: given(&msg.effort),
            ..SpawnOptions::default()
        };
        if let Some(command) = &policy.command {
            options.agent_argv = command.argv.clone();
        }
        if let Some(open) = &req.ask_command {
            options.shell = open.shell.clone();
        }
        if !req.chat() && options.effort.is_empty() {
            options.effort = self.default_terminal_effort(&req.agent);
        }
        if !req.is_shell {
            let asked = Request {
                model: !options.model.is_unknown(),
                effort: !options.effort.is_empty(),
                yolo: msg.yolo_mode.unwrap_or_default(),
                ..Request::default()
            };
            let harness = self.harnesses().harness_of(&req.agent);
            harness.accept(facts, &asked)?;
        }
        let launch = &policy.unattended_launch;
        if !launch.is_zero() {
            launch.validate()?;
            if !equal_fold(&req.agent, &launch.agent) {
                return Err(format!(
                    "unattended launch agent {} does not match spawn agent {}",
                    quote(&launch.agent),
                    quote(&req.agent)
                )
                .into());
            }
            if given(&msg.model) != launch.model.trim()
                || given(&msg.effort) != launch.effort.trim()
                || given(&msg.executable) != launch.executable.trim()
            {
                return Err("spawn message disagrees with unattended launch contract".into());
            }
            options = SpawnOptions {
                auto_approve: false,
                model: LaunchModel::Unknown,
                effort: String::new(),
                executable: String::new(),
                unattended_launch: launch.clone(),
                ..options
            };
        }
        let unattended = &options.unattended_launch;
        if policy.preserve_approval_route {
            let recorded =
                recorded_approval_route(&policy.approval_route, options.yolo_mode, unattended)?;
            apply_approval_route(&mut options, recorded.unwrap_or(ApprovalRoute::User))?;
        } else {
            let route = ApprovalRoute::resolve(options.yolo_mode, options.auto_approve, unattended);
            options.approval_route = route.as_str().into();
        }
        options.context_window_cap = self
            .launch_context_window_cap(msg.id.as_str(), &req.agent)
            .await;
        if req.terminal.is_empty() && !req.chat() {
            self.choose_launch_terminal(req);
        }
        let planned = self.plan_launch(req, &options).await?;
        req.lifetime = planned.lifetime;
        Ok(SpawnPlan {
            options,
            planned,
            agent: None,
        })
    }

    async fn plan_launch(
        &self,
        req: &SpawnRequest,
        options: &SpawnOptions,
    ) -> Result<Planned, Error> {
        if req.is_shell {
            return Ok(Planned {
                lifetime: Lifetime::InTerminal,
                conversation: LaunchConversation::Unchanged,
            });
        }
        let stored = req.existing.is_some() && !req.policy.from_ledger;
        let asked = LaunchRequest {
            terminal: attn_protocol::TerminalID::new(&req.terminal),
            conversation: req.resume_session_id.clone(),
            picker: options.resume_picker,
            unattended: req.policy.unattended_launch.clone(),
            lifetime: match stored {
                true => Some(self.lifetime(req.msg.id.as_str()).await),
                false => None,
            },
            ..LaunchRequest::new(Reason::Start, req.msg.id.clone())
        };
        self.adapter_of(&req.agent, req.kind).plan(&asked)
    }

    /// The terminal that shows the session already, or a new one.
    pub fn choose_launch_terminal(&self, req: &mut SpawnRequest) {
        let shown = self.terminals.of(req.msg.id.as_str()).into_iter().next();
        if let Some(primary) = shown.filter(|_| !req.adds_terminal) {
            req.terminal = primary;
            return;
        }
        req.terminal = uuid::Uuid::new_v4().to_string();
        if let Some(placement) = &mut req.placement {
            placement.terminal.clone_from(&req.terminal);
        }
    }

    /// Takes back what the plan told the machine. Without a plan the machine was told nothing.
    async fn rollback_plan(self: &Arc<Self>, session: &str, plan: Option<&SpawnPlan>) {
        let terminal = plan.map(|plan| &*plan.options.id).unwrap_or_default();
        if let Some(plan) = plan.filter(|_| !terminal.is_empty())
            && let Some(agent) = &plan.agent
        {
            let run = AgentLaunch::run_of(Some(agent), &plan.options);
            self.launch_committed(terminal, false, &agent.profile, &run)
                .await;
        }
        if self
            .store
            .across_profiles("check whether session exists during spawn rollback")
            .session(session)
            .await
            .is_none()
        {
            self.forget_monitor(session).await;
        }
        if !terminal.is_empty() {
            self.terminals.unexpect(terminal);
            self.kick_monitor_terminals();
        }
    }

    async fn spawn_shown_label(&self, req: &SpawnRequest) -> String {
        if let Some(session) = self
            .store
            .across_profiles("read existing session label during spawn")
            .session(req.msg.id.as_str())
            .await
        {
            return session.label;
        }
        match req.chosen_label() {
            "" if !req.is_shell => default_session_label(&req.cwd, req.msg.id.as_str()),
            label => label.into(),
        }
    }

    pub async fn spawn_session_record(&self, req: &SpawnRequest) -> Session {
        let now = rfc3339_nano(self.clock.wall());
        let state = if req.is_shell {
            SessionState::Idle
        } else {
            SessionState::Launching
        };
        let or_now = |at: &str| {
            if at.is_empty() {
                now.clone()
            } else {
                at.into()
            }
        };
        let kept = req.existing.as_ref().filter(|existing| {
            !req.policy.starts_launching && existing.state != SessionState::Recoverable
        });
        let (mut state, mut state_since, mut state_updated_at) = match kept {
            None => (state, now.clone(), now.clone()),
            Some(kept) => (
                kept.state.clone(),
                or_now(&kept.state_since),
                or_now(&kept.state_updated_at),
            ),
        };
        if !req.is_shell
            && self
                .facts_or_none(&req.agent, req.kind)
                .signals
                .launches_working
        {
            (state, state_since, state_updated_at) =
                (SessionState::Working, now.clone(), now.clone());
        }
        let priority = match &req.existing {
            Some(existing) => existing.priority,
            None => req.msg.priority.filter(|priority| *priority),
        };
        let parent = &req.parent_session_id;
        Session {
            id: req.msg.id.clone(),
            label: self.spawn_shown_label(req).await,
            agent: req.agent.clone(),
            directory: req.cwd.clone().into(),
            state,
            state_since,
            state_updated_at,
            last_seen: now,
            profile_id: req.profile.id.clone(),
            priority,
            parent_session_id: (!parent.is_empty()).then(|| SessionID::new(parent)),
            kind: req.kind.to_wire(),
            host: req.msg.host.clone(),
            command_terminal: req.policy.command.is_some().then_some(true),
            ..Session::default()
        }
    }

    async fn spawn_already_running(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        req: &SpawnRequest,
    ) -> Result<bool, Error> {
        if req.policy.from_ledger || req.chat() {
            return Ok(false);
        }
        if req.policy.resumes_launch {
            return self
                .launched_terminal_running(ctx, req.msg.id.as_str(), &req.terminal)
                .await;
        }
        Ok(req.existing.is_some() && self.session_live(req.msg.id.as_str()).await)
    }

    /// Why a launch that is stored ends though its terminal runs. None while nothing ended it.
    fn launch_ended(&self, ctx: &CancelCtx, req: &SpawnRequest) -> Option<Error> {
        let closing = self
            .sessions
            .lifecycles()
            .launch_closing(req.msg.id.as_str());
        let ended = ctx.err().or(closing.then_some(CtxError::Canceled));
        ended
            .filter(|_| req.recorded)
            .map(|err| err.to_string().into())
    }

    /// True when the session's terminal ran already.
    async fn execute_spawn(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        req: &mut SpawnRequest,
        plan: &mut SpawnPlan,
    ) -> Result<bool, Error> {
        if req.adds_terminal {
            return self.execute_added_terminal(ctx, req, plan).await;
        }
        let id = req.msg.id.as_str().to_owned();
        let running = self.spawn_already_running(ctx, req).await;
        if !matches!(running, Ok(false)) {
            self.rollback_plan(&id, Some(plan)).await;
            running?;
            if let Some(ended) = self.launch_ended(ctx, req) {
                return Err(ended);
            }
            self.finish_started_launch(&id).await;
            return Ok(true);
        }
        plan.options.id.clone_from(&req.terminal);
        let record = self.spawn_session_record(req).await;
        let session = match self.add_spawned_session(req, record).await {
            Ok(session) => session,
            Err(err) => {
                self.rollback_plan(&id, Some(plan)).await;
                return Err(failed("persist session launch intent", err.into()));
            }
        };
        if let Err(err) = self.keep_launch_intent(req, plan).await {
            self.rollback_plan(&id, Some(plan)).await;
            if req.discards_session_on_failure() {
                self.discard_spawn_session(&id).await;
            }
            return Err(failed("persist terminal launch intent", err.into()));
        }
        self.store
            .set_session_launched_at(&id, req.started_at)
            .await;
        if !req.policy.opened_by_agent.is_empty() {
            self.store
                .set_opened_by_agent(&id, &req.policy.opened_by_agent)
                .await;
        }
        pausepoint::at(pausepoints::SESSION_LINK_SETTING).await;
        let previous = self.lifetime(&id).await;
        if let Err(err) = self.store.set_session_lifetime(&id, req.lifetime).await {
            self.logf(&format!("spawn: {err}"));
        }
        self.record_launch_conversation(&id, &plan.planned, "spawn")
            .await;
        if req.existing.is_none()
            && req.resume_session_id.is_empty()
            && !req.msg.resume_picker.unwrap_or_default()
            && self.on(&setting::ACTIVITY_ENABLED)
            && self.generates_activity(&session)
        {
            let store = &self.store;
            store
                .set_session_activity_cursor(&id, ACTIVITY_START_CURSOR)
                .await;
        }
        if let Err(err) = self.start_spawned(ctx, req, plan, session, previous).await {
            self.abandon_spawn(req, plan, previous).await;
            return Err(err);
        }
        let facts = vec![Event::new(SESSION_LAUNCH_CHANGED, &id)];
        self.end_launch(&id, facts).await;
        if req.is_shell {
            self.clear_exit_screen_before(&id, req.started_at).await;
        } else {
            pausepoint::at(pausepoints::AGENT_TERMINAL_STARTED).await;
        }
        Ok(false)
    }

    async fn start_spawned(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        req: &SpawnRequest,
        plan: &mut SpawnPlan,
        session: Session,
        previous: Lifetime,
    ) -> Result<(), Error> {
        if let Some(before) = &req.policy.before_terminal {
            before().await?;
        }
        if !req.is_shell {
            let launch = self.build_agent_spawn_launch(req, plan).await?;
            plan.agent = Some(AgentLaunch {
                previous_lifetime: Some(previous),
                ..launch
            });
        }
        match req.chat() {
            true => self.start_session_chat(ctx, session, plan).await?,
            false => self.start_session_terminal(ctx, session, plan).await?,
        }
        pausepoint::at(pausepoints::LAUNCH_TERMINAL_STARTED).await;
        if let Some(ended) = self.launch_ended(ctx, req) {
            _ = self.cleanup_spawned_runtime(req, plan).await;
            return Err(ended);
        }
        Ok(())
    }

    async fn keep_launch_intent(
        &self,
        req: &SpawnRequest,
        plan: &SpawnPlan,
    ) -> Result<(), StoreError> {
        let id = req.msg.id.as_str();
        let mut intent = launch_intent_of(&plan.options);
        intent.asks = self.launched_with_asks(id).await;
        intent.agent_tools = self.carries_agent_tools(&req.agent, req.kind).await;
        self.launch_vent_intent(id).await.apply_to(&mut intent);
        intent.command = req.policy.command.clone();
        self.store.set_launch_intent(id, intent).await
    }

    async fn abandon_spawn(
        self: &Arc<Self>,
        req: &SpawnRequest,
        plan: &SpawnPlan,
        previous: Lifetime,
    ) {
        let id = req.msg.id.as_str();
        let discards = req.discards_session_on_failure();
        if !discards && req.lifetime != previous {
            _ = self.store.set_session_lifetime(id, previous).await;
        }
        self.rollback_plan(id, Some(plan)).await;
        if discards {
            self.discard_spawn_session(id).await;
        }
    }

    /// Whether the launch makes the chat of a bot.
    pub async fn makes_bot(&self, req: &SpawnRequest) -> bool {
        req.policy.bot.is_some()
            || req.policy.resumes_launch && self.bot_of_session(req.msg.id.as_str()).await.is_some()
    }

    async fn add_spawned_session(
        &self,
        req: &SpawnRequest,
        session: Session,
    ) -> Result<Session, StoreError> {
        let Some(made) = req.policy.bot.clone() else {
            let label = req.chosen_label();
            return self.store.add_checked_unless_teardown(session, label).await;
        };
        let facts = vec![Event::new(BOT_CHANGED, &made.id)];
        let id = session.id.clone();
        self.store.add_bot_chat(&id, made, session, facts).await
    }

    pub async fn record_launch_conversation(&self, session: &str, planned: &Planned, what: &str) {
        let Some(conversation) = planned.conversation.recorded() else {
            return;
        };
        if self.store.resume_session_id(session).await == conversation {
            return;
        }
        if conversation.is_empty() {
            self.store.set_resume_session_id(session, "").await;
            return;
        }
        let kept = self
            .store
            .transition_session_resume_id(session, conversation, Vec::new());
        if let Err(err) = kept.await {
            self.logf(&format!(
                "{what}: persist launched conversation for session {session}: {err}"
            ));
        }
    }

    async fn build_agent_spawn_launch(
        &self,
        req: &SpawnRequest,
        plan: &mut SpawnPlan,
    ) -> Result<AgentLaunch, Error> {
        let (id, policy) = (req.msg.id.as_str(), &req.policy);
        let context = self.agent_launch_context(id, &req.agent, req.kind).await?;
        let launch = AgentLaunch {
            initial_prompt: req.initial_prompt.clone(),
            lifetime: Some(req.lifetime),
            profile: req.profile.id.to_string(),
            monitor: self.monitor_launch(id).await,
            started_at: Some(req.started_at),
            install_workflow_skill: policy.install_workflow_skill,
            require_workflow_skill: policy.require_workflow_skill,
            install_attn_stack: policy.install_workflow_skill
                && self.on(&setting::ATTN_STACK_ENABLED),
            added_terminal: req.adds_terminal,
            fresh_cost: req.existing.is_none() && req.resume_session_id.is_empty(),
            worked_folders: self.worked_folders(req.profile.id.as_str()).await,
            keeps_failed_start: self.makes_bot(req).await,
            permission_mode: self.asked_permission_mode(req),
            ..context
        };
        plan.options = with_lifecycle_id(std::mem::take(&mut plan.options));
        Ok(launch)
    }

    fn asked_permission_mode(&self, req: &SpawnRequest) -> ChatPermissionMode {
        let offers_yolo =
            || (self.adapter(&req.agent, req.kind)).is_ok_and(|a| a.facts().options.yolo);
        match req.msg.yolo_mode {
            Some(true) if req.chat() && offers_yolo() => ChatPermissionMode::Yolo,
            Some(false) if req.chat() && offers_yolo() => ChatPermissionMode::AcceptEdits,
            _ => ChatPermissionMode::default(),
        }
    }

    async fn machine_launch_of(
        &self,
        session: &Session,
        plan: &SpawnPlan,
    ) -> Result<MachineLaunch, Error> {
        let agent = plan.agent.as_ref().map(serde_json::to_string).transpose()?;
        let mut start = MachineLaunch {
            launch: serde_json::to_string(&plan.options)?,
            agent,
            ..MachineLaunch::default()
        };
        if let Some(host) = session.host.as_deref().filter(|host| !host.is_empty()) {
            self.outpost_conn(host).await?;
            start.host_name = Some(self.outpost_name(host).await);
            let copy = self
                .store
                .home()
                .launch_copy(session.id.as_str(), &plan.options.id)
                .await;
            start.copy = Some(copy?);
        }
        Ok(start)
    }

    async fn start_session_terminal(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: Session,
        plan: &SpawnPlan,
    ) -> Result<(), Error> {
        let terminal = &plan.options.id;
        let start = self.machine_launch_of(&session, plan).await?;
        self.expect_terminal(terminal, session.id.as_str()).await;
        let from = self.latest_view_mark(session.id.as_str()).await;
        let asked = TerminalStartMessage {
            host: deref(&session.host).into(),
            host_name: start.host_name,
            copy: start.copy,
            session,
            terminal_id: attn_protocol::TerminalID::new(terminal),
            launch: start.launch,
            agent: start.agent,
            ..TerminalStartMessage::default()
        };
        self.call::<_, Nothing>(ctx, asked).await?;
        self.terminals.note_started(terminal, from);
        Ok(())
    }

    async fn start_session_chat(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: Session,
        plan: &SpawnPlan,
    ) -> Result<(), Error> {
        let start = self.machine_launch_of(&session, plan).await?;
        let asked = ChatStartMessage {
            host: deref(&session.host).into(),
            host_name: start.host_name,
            copy: start.copy,
            session,
            launch: start.launch,
            agent: start.agent,
            ..ChatStartMessage::default()
        };
        self.call::<_, Nothing>(ctx, asked).await?;
        Ok(())
    }

    async fn execute_added_terminal(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        req: &SpawnRequest,
        plan: &mut SpawnPlan,
    ) -> Result<bool, Error> {
        let id = req.msg.id.as_str();
        let Some(session) = req.existing.clone().filter(|_| !req.chat()) else {
            self.rollback_plan(id, Some(plan)).await;
            return Err(format!("session {id} is a chat, which has no terminal to add").into());
        };
        plan.options.id.clone_from(&req.terminal);
        let started = async {
            plan.agent = Some(self.build_agent_spawn_launch(req, plan).await?);
            self.start_session_terminal(ctx, session, plan).await
        }
        .await;
        if started.is_err() {
            self.rollback_plan(id, Some(plan)).await;
        }
        started.map(|()| false)
    }

    async fn cleanup_spawned_runtime(
        self: &Arc<Self>,
        req: &SpawnRequest,
        plan: &SpawnPlan,
    ) -> Result<(), Error> {
        if req.chat() {
            let resumed = plan.agent.as_ref().is_some_and(|agent| !agent.fresh_cost);
            let released = AgentLaunchCloseMessage {
                keeps_log: Some(resumed).filter(|keeps| *keeps),
                agent: Some(req.agent.clone()),
                kind: Some(req.kind.to_wire()),
                profile: Some(req.profile.id.clone()),
                ..super::agent_close_machine::phase_of(req.msg.id.as_str(), "released")
            };
            return self.agent_close_call(released).await.map(drop);
        }
        let terminal = &*plan.options.id;
        if terminal.is_empty() {
            return Ok(());
        }
        let killed = self.kill_terminal_runtime(terminal, libc::SIGTERM).await;
        let ctx = CancelCtx::background();
        let removed = self.remove_terminal_runtime(&ctx, terminal).await;
        match killed {
            Ok(()) => removed,
            Err(killed) => Err(join_errors(killed, removed)),
        }
    }

    async fn commit_spawn(
        self: &Arc<Self>,
        req: &mut SpawnRequest,
        plan: &SpawnPlan,
    ) -> Result<(), Error> {
        let id = req.msg.id.as_str().to_owned();
        let current = self
            .store
            .across_profiles("confirm spawned session is still open before committing")
            .session(&id)
            .await;
        let closing = self.store.session_close_intentional_checked(&id).await;
        let Some(session) = current.filter(|_| !closing.unwrap_or_default()) else {
            let cleaned = self.cleanup_spawned_runtime(req, plan).await;
            self.rollback_plan(&id, Some(plan)).await;
            let gone = format!("spawned session {id} is no longer open");
            return Err(match cleaned {
                Ok(()) => gone.into(),
                Err(err) => format!("{gone}; clean up spawned runtime: {err}").into(),
            });
        };
        if req.adds_terminal {
            self.place_spawned(req, plan, &session, None).await?;
            #[expect(
                clippy::disallowed_methods,
                reason = "the app is told once the session is placed"
            )]
            self.publish_fact(SESSION_REREGISTERED, &id).await;
            return Ok(());
        }
        self.mark_session_live(&id);
        if req.recorded {
            self.announce_committed().await;
        } else if req.existing.is_some() {
            #[expect(
                clippy::disallowed_methods,
                reason = "the app is told once the session is live"
            )]
            self.publish_fact(SESSION_REREGISTERED, &id).await;
        } else {
            self.place_spawned(req, plan, &session, Some(SESSION_REGISTERED))
                .await?;
        }
        if req.existing.is_some() && !plan.options.id.is_empty() {
            self.publish_ephemeral(EphemeralFact::SessionRespawned {
                session: id.clone(),
                terminal: plan.options.id.clone(),
            })
            .await;
            pausepoint::at(pausepoints::SESSION_RESPAWNED).await;
        }
        self.record_recent_location(session.profile_id.as_str(), req.host(), &req.cwd)
            .await;
        Ok(())
    }

    async fn record_recent_location(self: &Arc<Self>, profile: &str, host: &str, cwd: &str) {
        if self.is_here(host) {
            let here = self.store.machine_id();
            self.store
                .for_profile(profile)
                .upsert_recent_location(here, cwd, "")
                .await;
            return;
        }
        let d = self.clone();
        let (profile, host, cwd) = (profile.to_string(), host.to_string(), cwd.to_string());
        self.life.go("recordRemoteRecentLocation", async move {
            let (folder, root) = d.resolve_remote_recent_location(&host, &cwd).await;
            d.store
                .for_profile(&profile)
                .upsert_recent_location(&host, &folder, &root)
                .await;
            pausepoint::at(pausepoints::REMOTE_RECENT_RECORDED).await;
        });
    }

    async fn resolve_remote_recent_location(
        self: &Arc<Self>,
        host: &str,
        cwd: &str,
    ) -> (String, String) {
        let inspected = self
            .inspect_remote_checkout(&CancelCtx::background(), host, cwd)
            .await;
        match inspected {
            Err(err) => {
                self.logf(&format!(
                    "recent location {cwd} on {host} recorded unresolved: {err}"
                ));
                (cwd.into(), String::new())
            }
            Ok(found) if found.main_repo != found.repo_root => {
                (found.main_repo.clone(), found.main_repo)
            }
            Ok(found) => (found.cwd.into_unverified_string(), found.repo_root),
        }
    }

    /// A session that cannot be placed does not run on.
    async fn place_spawned(
        self: &Arc<Self>,
        req: &mut SpawnRequest,
        plan: &SpawnPlan,
        session: &Session,
        announced: Option<&'static str>,
    ) -> Result<(), Error> {
        let requester = req.policy.requester.as_ref();
        let placement = req.placement.as_ref();
        let placed = self
            .place_announcing(session, placement, requester, announced)
            .await;
        match placed {
            Ok(placed) => {
                req.placed = placed;
                Ok(())
            }
            Err(err) => {
                let cleaned = self.cleanup_spawned_runtime(req, plan).await;
                self.rollback_plan(session.id.as_str(), Some(plan)).await;
                if !req.adds_terminal && req.discards_session_on_failure() {
                    self.discard_spawn_session(session.id.as_str()).await;
                }
                Err(join_errors(err, cleaned))
            }
        }
    }

    pub async fn run_spawn_pipeline(
        self: &Arc<Self>,
        msg: SpawnSessionMessage,
        policy: SpawnPolicy,
        run: Option<LaunchRun>,
    ) -> Result<Placed, Error> {
        let maintenance = &self.repositories.maintenance;
        let protection = maintenance
            .protect_from_automatic_cleanup(self.life.ctx())
            .await;
        let placed = self
            .run_spawn_pipeline_protected(&protection, msg, policy, run)
            .await;
        drop(protection);
        let placed = placed?;
        self.finish_launch(&placed).await;
        Ok(placed)
    }

    /// Tells the terminal's machine that its launch stands. No lock is held.
    pub async fn finish_launch(self: &Arc<Self>, placed: &Placed) {
        self.complete_launch(placed.completion.as_ref()).await;
    }

    pub async fn complete_launch(self: &Arc<Self>, completion: Option<&LaunchCompletion>) {
        if let Some(done) = completion {
            self.launch_committed(&done.terminal, true, &done.profile, &done.run)
                .await;
        }
    }

    async fn prepare_spawn_prelock(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        mut msg: SpawnSessionMessage,
        policy: SpawnPolicy,
    ) -> Result<Prepared, Error> {
        let repository = self.route_repository_start(ctx, &mut msg, &policy).await?;
        let mut req = Box::new(self.validate_spawn_prelock(msg, policy).await?);
        if let Some(running) = req.ask_command.as_ref().map(|open| &open.open_shell)
            && !running.is_empty()
        {
            return Ok(Prepared::ShowRunning(running.clone()));
        }
        req.repository = repository;
        let (id, conversation) = (req.msg.id.as_str(), deref(&req.msg.resume_session_id));
        if !req.is_shell {
            self.held_in_other_kind(id, req.kind.as_str(), conversation)
                .await?;
            let adapter = self.adapter_of(&req.agent, req.kind);
            if adapter.facts().recovery == Recovery::ByServer {
                let taken = ConversationRef {
                    harness: self.harnesses().harness_of(&req.agent).id,
                    profile: req.profile.id.to_string(),
                    host: req.host().into(),
                    id: conversation.into(),
                    lifetime: Some(Lifetime::InServer),
                    ..ConversationRef::default()
                };
                adapter.conversations().admit(&taken).await?;
            }
        }
        let holder = self
            .server_holder(req.profile.id.as_str(), req.host(), conversation)
            .await;
        match holder.filter(|holder| holder != id) {
            Some(holder) => Ok(Prepared::ShowHolder(holder, req)),
            None => Ok(Prepared::Run(req)),
        }
    }

    /// The open session that has the conversation in its harness's server.
    async fn server_holder(&self, profile: &str, host: &str, conversation: &str) -> Option<String> {
        let machine = self.machine_for(host);
        let holder = self
            .store
            .for_profile(profile)
            .open_session_holding_on_host(machine.id(), conversation)
            .await;
        let held = !holder.is_empty() && self.lifetime(holder.as_str()).await == Lifetime::InServer;
        held.then(|| holder.into_inner())
    }

    /// Runs a start whose checkout the caller protects. The caller finishes the launch once it holds no lock.
    pub async fn run_spawn_pipeline_protected(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        msg: SpawnSessionMessage,
        policy: SpawnPolicy,
        run: Option<LaunchRun>,
    ) -> Result<Placed, Error> {
        if deref(&msg.host).is_empty() {
            self.await_harness(protection.ctx(), &msg.agent).await;
        }
        let (ctx, _limit) =
            self.clock
                .with_timeout(protection.ctx(), SPAWN_PREPARE_TIMER, SPAWN_PREPARE_LIMIT);
        let failing = Failing {
            id: msg.id.as_str().to_owned(),
            user_started: policy.user_started,
            resumes_launch: policy.resumes_launch,
        };
        let id = &*failing.id;
        match self.prepare_spawn_prelock(&ctx, msg, policy).await {
            Ok(Prepared::Run(req)) => {
                let _lease = self.lock_session_lifecycle(id).await;
                Box::pin(self.run_spawn_request_locked(&ctx, protection, req, run)).await
            }
            Ok(Prepared::ShowRunning(shown)) => {
                self.end_launch_run(id, run).await;
                Ok(Placed {
                    session: failing.id,
                    shown,
                    ..Placed::default()
                })
            }
            Ok(Prepared::ShowHolder(holder, req)) => {
                let shown = self
                    .show_holder(protection, &holder, &req.msg, &req.policy)
                    .await;
                self.end_launch_run(id, run).await;
                shown
            }
            Err(err) => {
                let closing = self.sessions.lifecycles().launch_closing(id);
                let settled = self.handle_spawn_failure(&failing, false, &err, false, closing);
                Box::pin(settled).await;
                self.end_launch_run(id, run).await;
                Err(err)
            }
        }
    }

    /// Refuses the start that `run_spawn_pipeline_locked` would refuse before anything runs, and leaves all as it is.
    pub async fn check_spawn_locked(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        msg: SpawnSessionMessage,
        policy: SpawnPolicy,
    ) -> Result<(), Error> {
        let (ctx, _limit) =
            self.clock
                .with_timeout(protection.ctx(), SPAWN_PREPARE_TIMER, SPAWN_PREPARE_LIMIT);
        match self.prepare_spawn_prelock(&ctx, msg, policy).await? {
            Prepared::ShowHolder(holder, req) => Err(already_open(&req, &holder)),
            Prepared::Run(_) | Prepared::ShowRunning(_) => Ok(()),
        }
    }

    /// The caller holds the session's lease.
    pub async fn run_spawn_pipeline_locked(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        msg: SpawnSessionMessage,
        policy: SpawnPolicy,
        run: Option<LaunchRun>,
    ) -> Result<Placed, Error> {
        let (ctx, _limit) =
            self.clock
                .with_timeout(protection.ctx(), SPAWN_PREPARE_TIMER, SPAWN_PREPARE_LIMIT);
        let failing = Failing {
            id: msg.id.as_str().to_owned(),
            user_started: policy.user_started,
            resumes_launch: policy.resumes_launch,
        };
        let err = match self.prepare_spawn_prelock(&ctx, msg, policy).await {
            Ok(Prepared::Run(req)) => {
                return Box::pin(self.run_spawn_request_locked(&ctx, protection, req, run)).await;
            }
            Ok(Prepared::ShowRunning(shown)) => {
                self.end_launch_run(&failing.id, run).await;
                return Ok(Placed {
                    session: failing.id,
                    shown,
                    ..Placed::default()
                });
            }
            Ok(Prepared::ShowHolder(holder, req)) => already_open(&req, &holder),
            Err(err) => err,
        };
        let closing = self.sessions.lifecycles().launch_closing(&failing.id);
        Box::pin(self.handle_spawn_failure(&failing, false, &err, true, closing)).await;
        self.end_launch_run(&failing.id, run).await;
        Err(err)
    }

    async fn end_launch_run(&self, id: &str, run: Option<LaunchRun>) {
        if let Some(run) = run {
            drop(run);
            self.settle_launch_phase_after_run(id).await;
        }
    }

    async fn run_spawn_request_locked(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        protection: &ForegroundProtection,
        mut req: Box<SpawnRequest>,
        mut run: Option<LaunchRun>,
    ) -> Result<Placed, Error> {
        let failing = req.failing();
        let mut ran_steps = false;
        let launched = self
            .run_spawn_request(ctx, protection, &mut req, &mut run, &mut ran_steps)
            .await;
        drop(req);
        let closing = self.sessions.lifecycles().launch_closing(&failing.id);
        self.end_launch_run(&failing.id, run).await;
        if let Err(err) = &launched {
            let settled = self.handle_spawn_failure(&failing, ran_steps, err, true, closing);
            Box::pin(settled).await;
        }
        launched
    }

    async fn run_spawn_request(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        protection: &ForegroundProtection,
        req: &mut SpawnRequest,
        run: &mut Option<LaunchRun>,
        ran_steps: &mut bool,
    ) -> Result<Placed, Error> {
        let id = req.msg.id.as_str().to_owned();
        if self.session_teardown_in_flight(&id) {
            return Err(format!("session {id} is closing").into());
        }
        if req.policy.only_if_hidden && !self.hidden(&id).await {
            if self
                .store
                .across_profiles("check whether hidden session closed before showing")
                .session(&id)
                .await
                .is_none()
            {
                return Err(self.session_closed(&format!("show session {id}")));
            }
            return Ok(Placed {
                session: id,
                ..Placed::default()
            });
        }
        if let Some(err) = ctx.err() {
            return Err(format!("prepare session launch: {err}").into());
        }
        self.normalize_spawn_request(req).await?;
        if run.is_none() {
            let phase = self.session_phase(&id).await;
            let lifecycles = self.sessions.lifecycles();
            let attached = !req.policy.from_ledger
                && req.existing.is_some()
                && matches!(phase, SessionPhase::Live | SessionPhase::Hidden);
            *run = Some(match attached {
                true => lifecycles.begin_attached_run(self.life.ctx(), &id)?,
                false => {
                    let begun = lifecycles.begin_launch(self.life.ctx(), &id);
                    begun.map_err(|err| err.to_string())?
                }
            });
        }
        let Some(run) = run else {
            return Err(format!("session {id} has no launch").into());
        };
        if let Some(err) = run.ctx.err() {
            return Err(err.to_string().into());
        }
        self.begin_launch(req).await?;
        *ran_steps = true;
        Box::pin(self.run_launch(&run.ctx, protection, req)).await
    }

    /// Leaves the session of a start that failed as something the user can go on with, or removes it.
    async fn handle_spawn_failure(
        self: &Arc<Self>,
        failing: &Failing,
        ran_steps: bool,
        err: &Error,
        locked: bool,
        launch_closing: bool,
    ) {
        let id = &*failing.id;
        if self
            .store
            .across_profiles("check whether failed spawn session is still open")
            .session(id)
            .await
            .is_none()
        {
            return;
        }
        if self.is_session_launching(id).await {
            if failing.resumes_launch && !ran_steps && !launch_closing {
                let _lease = match locked {
                    true => None,
                    false => Some(self.lock_session_lifecycle(id).await),
                };
                self.fail_launch_before_its_steps(id, failing.user_started, err)
                    .await;
            }
            return;
        }
        if !self.session_live(id).await && !self.server_owns(id).await {
            let monitor = self.start_session_monitor(id).await;
            if let Some(monitor) = monitor {
                monitor.record_process_exit().await;
            }
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "the app is told once the monitor knows of the exit"
        )]
        self.publish_fact(SESSION_REREGISTERED, id).await;
    }

    /// The last step of a launch.
    pub async fn start_launch_terminal(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        req: &mut SpawnRequest,
    ) -> Result<Placed, Error> {
        self.settle_launch_model(ctx, req).await?;
        if let Some(existing) = req.existing.as_ref().filter(|_| !req.adds_terminal) {
            let placement = req.placement.as_ref();
            let requester = req.policy.requester.as_ref();
            req.placed = self
                .place_announcing(existing, placement, requester, None)
                .await?;
            req.placement = None;
        }
        let mut plan = Box::pin(self.resolve_spawn_intent(req)).await?;
        if Box::pin(self.execute_spawn(ctx, req, &mut plan)).await? {
            return Ok(Placed {
                session: req.msg.id.as_str().to_owned(),
                ..Placed::default()
            });
        }
        if let Some(opener) = req.policy.opener.filter(|_| req.ask_command.is_some()) {
            let size = PtySize {
                cols: req.msg.cols as u16,
                rows: req.msg.rows as u16,
                xpixel: 0,
                ypixel: 0,
            };
            self.terminals.claim_size(opener, &req.terminal, size);
        }
        Box::pin(self.commit_spawn(req, &plan)).await?;
        if let Some(open) = req.ask_command.take() {
            self.run_ask_command(req.msg.id.as_str(), open).await;
        } else {
            let (command, typed) = (deref(&req.msg.command), deref(&req.msg.typed));
            self.type_as_started(req.msg.id.as_str(), command, typed)
                .await;
        }
        let options = &plan.options;
        let agent = plan.agent.as_ref().filter(|_| !options.id.is_empty());
        Ok(Placed {
            session: req.msg.id.as_str().to_owned(),
            completion: agent.map(|agent| LaunchCompletion {
                terminal: options.id.clone(),
                profile: agent.profile.clone(),
                run: AgentLaunch::run_of(Some(agent), options),
            }),
            ..req.placed.clone()
        })
    }

    async fn show_holder(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        holder: &str,
        asked: &SpawnSessionMessage,
        policy: &SpawnPolicy,
    ) -> Result<Placed, Error> {
        let (spawn, mut shown) = self.spawn_showing(holder, asked.cols, asked.rows).await?;
        if let Some(placement) = &asked.placement {
            shown.launch_placement = Some(LaunchPlacement::requested(placement));
        }
        shown.user_started = policy.user_started;
        shown.requester.clone_from(&policy.requester);
        Box::pin(self.run_spawn_pipeline_protected(protection, spawn, shown, None)).await
    }
}
