//! The steps of a launch, which are stored and shown, so that a restart or the user can go on with one.

use std::sync::Arc;

use attn_foundation::config;
use attn_foundation::crashpoint;
use attn_foundation::protocol::SESSION_KIND_CHAT;
use attn_git::checkout::Admission;
use attn_harness::Error;
use attn_harness::harness::{Kind, Lifetime};
use attn_protocol::{
    AttachSessionMessage, LaunchChoices, LaunchStep, LaunchWorktree, RetryLaunchMessage,
    RetryLaunchResultMessage, Session, SpawnResultMessage, SpawnSessionMessage,
};
use attn_rt::bus::Event;
use attn_rt::files::{self, Fs};
use attn_rt::golang::{self, rfc3339_nano};
use attn_rt::receive::{Beside, Denied, From, Recovery, Refusal, Rules, within_profile};
use attn_rt::{BoxFuture, CancelCtx, pausepoint};
use attn_store::SessionLaunch;
use serde_json::json;

use super::launch_request::{LaunchPolicy, LaunchRequest};
use super::session_lifecycle::{LaunchRun, SessionPhase};
use super::session_profile::{LaunchPlacement, Placed};
use super::spawn_pipeline::{SpawnPolicy, SpawnRequest, deref, expand_home, names_home};
use crate::crew::failed;
use crate::daemon::facts::*;
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features, Step as StartStep};
use crate::pausepoints;
use crate::repositories::checkout_coordinator::LeaseKind;
use crate::repositories::launch_worktree::{
    LaunchRecord, LaunchedWorktree, WorktreeLaunch, WorktreeStep,
};
use crate::repositories::worktree_maintenance::{CleanupProtection, ForegroundProtection};

const CRASH_LAUNCH_STEP_RUNNING: &str = "launch-step-running-crash";

const STEP_MACHINE: &str = "machine";
const STEP_HARNESS: &str = "harness";
const STEP_NOTEBOOK: &str = "notebook";
const STEP_REPOSITORY: &str = "repository";
const STEP_TERMINAL: &str = "terminal";
const STEP_CONVERSATION: &str = "conversation";

const PENDING: &str = "pending";
const RUNNING: &str = "running";
const DONE: &str = "done";
const FAILED: &str = "failed";

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::spawn_session,
        Beside,
        within_profile(|d: &Daemon, profile, m: &SpawnSessionMessage| {
            Box::pin(d.allow_spawn(profile, m))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(Daemon::refuse_spawn),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::retry_launch_asked,
        Beside,
        within_profile(|d: &Daemon, profile, m: &RetryLaunchMessage| {
            Box::pin(d.require_session_in_profile(profile, &m.session_id))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(Daemon::refuse_retry_launch),
            ..Rules::default()
        },
    );
    f.step(StartStep::ResumeLaunches, |d, _| {
        Box::pin(async move {
            d.resume_launches().await;
            Ok(())
        })
    });
}

/// What tells the attn commands in a terminal which daemon and data they belong to.
pub fn spawn_routing_env(fs: &Fs, data_dir: &str) -> Vec<String> {
    let routes = [
        ("ATTN_INSTANCE", config::instance()),
        ("ATTN_DB_PATH", config::db_path()),
        ("ATTN_SOCKET_PATH", config::socket_path()),
        ("ATTN_WS_PORT", config::ws_port(fs)),
        ("ATTN_CONFIG_PATH", config::config_path()),
        ("ATTN_PLUGIN_DIR", config::plugin_dir()),
    ];
    let mut env = config::session_marker_env(fs, data_dir).to_vec();
    env.push(format!("ATTN_DATA_DIR={data_dir}"));
    env.extend(routes.map(|(name, value)| format!("{name}={value}")));
    env
}

fn run_env(fs: &Fs, data_dir: &str, lifecycle: &str) -> Vec<String> {
    let mut env = spawn_routing_env(fs, data_dir);
    env.push(format!("ATTN_RUNTIME_LIFECYCLE={lifecycle}"));
    env
}

/// One step of a launch, as it is shown, and what it does.
pub struct Step {
    pub step: LaunchStep,
    pub run: StepRun,
}

#[derive(Clone)]
pub enum StepRun {
    Machine,
    Harness,
    Notebook,
    Repository,
    Worktree(WorktreeStep),
    /// Starts the terminal or the chat. Only the last step.
    Start,
}

impl Step {
    fn new(kind: &str, label: String, run: StepRun) -> Step {
        Step {
            step: LaunchStep {
                kind: kind.into(),
                label,
                ..LaunchStep::default()
            },
            run,
        }
    }
}

fn wire_steps(steps: &[Step]) -> Vec<LaunchStep> {
    steps.iter().map(|step| step.step.clone()).collect()
}

/// Takes over what was done before the launch was cut. A repository is known by its kind, as its label can change.
fn adopt(steps: &mut [Step], stored: &[LaunchStep]) {
    for step in steps {
        let step = &mut step.step;
        let done = stored.iter().find(|stored| {
            stored.state == DONE
                && stored.kind == step.kind
                && (stored.kind == STEP_REPOSITORY || stored.label == step.label)
        });
        if let Some(done) = done {
            *step = done.clone();
        }
    }
}

fn has_failed(steps: &[LaunchStep]) -> bool {
    steps.iter().any(|step| step.state == FAILED)
}

impl LaunchRequest {
    pub fn resumed(self) -> (SpawnSessionMessage, SpawnPolicy) {
        let LaunchPolicy {
            command,
            install_workflow_skill,
            require_workflow_skill,
            parent_session_id,
            unattended_launch,
            approval_route,
            preserve_approval_route,
            user_started,
            starts_launching,
        } = self.policy;
        let policy = SpawnPolicy {
            command,
            install_workflow_skill,
            require_workflow_skill,
            parent_session_id,
            unattended_launch,
            approval_route,
            preserve_approval_route,
            user_started,
            starts_launching,
            resumes_launch: true,
            ..SpawnPolicy::default()
        };
        let spawn = SpawnSessionMessage {
            placement: None,
            ..self.spawn
        };
        (spawn, policy)
    }
}

/// What a stored start came to: something placed, or a command that runs once no lock of the session is held.
pub enum Again<T> {
    Placed(T),
    Command(Box<SpawnSessionMessage>, Box<SpawnPolicy>),
}

/// Keeps what the worktree of a launch comes to.
struct Recorded {
    d: Arc<Daemon>,
    /// None for a launch that the store does not have.
    session: Option<Session>,
    label: String,
    stored: LaunchRequest,
}

impl LaunchRecord for Recorded {
    fn moved(&self, cwd: String) -> BoxFuture<attn_git::Result<()>> {
        let (d, label) = (self.d.clone(), self.label.clone());
        let session = self.session.clone();
        Box::pin(async move {
            let Some(session) = session else {
                return Ok(());
            };
            let id = session.id.clone();
            let session = Session {
                directory: cwd,
                ..session
            };
            let moved = d.store.add_checked_unless_teardown(session, &label).await;
            let moved = moved.map(drop);
            moved.map_err(|err| git_error(&format!("move session {id} into its worktree: {err}")))
        })
    }

    fn progressed(&self, worktree: LaunchedWorktree) -> BoxFuture<attn_git::Result<()>> {
        let (d, id) = (self.d.clone(), self.stored.spawn.id.clone());
        let stored = LaunchRequest {
            worktree: Some(worktree),
            ..self.stored.clone()
        };
        let recorded = self.session.is_some();
        Box::pin(async move {
            if !recorded {
                return Ok(());
            }
            let request = golang::json(&stored).map_err(|err| git_error(&err))?;
            let stored = d.store.set_launch_request(&id, &request).await;
            stored.map_err(|err| git_error(&err))
        })
    }
}

impl Daemon {
    pub async fn run_env(&self, lifecycle: &str) -> Vec<String> {
        let lifecycle = lifecycle.to_string();
        let data_dir = self.data_root.to_string_lossy().into_owned();
        files::run(move |fs| run_env(fs, &data_dir, &lifecycle)).await
    }

    pub async fn spawn_session(self: Arc<Self>, from: From<Self>, m: SpawnSessionMessage) {
        let (client, id) = (from.client, m.id.clone());
        let mut m = m;
        if m.profile_id.trim().is_empty() {
            m.profile_id = from.profile;
        }
        let policy = SpawnPolicy {
            user_started: true,
            requester: Some(client.clone()),
            opener: Some(client.id),
            ..SpawnPolicy::default()
        };
        let given = |text: String| (!text.is_empty()).then_some(text);
        let answer = match self.run_spawn_pipeline(m, policy, None).await {
            Ok(placed) => SpawnResultMessage {
                id: placed.session,
                success: true,
                shown: given(placed.shown),
                desktop_id: given(placed.pane_id.clone()).map(|_| placed.desktop_id),
                pane_id: given(placed.pane_id),
                ..SpawnResultMessage::default()
            },
            Err(err) => SpawnResultMessage {
                id,
                error: Some(err.to_string()),
                ..SpawnResultMessage::default()
            },
        };
        self.send_to_client(&client, &answer);
    }

    async fn launch_steps(self: &Arc<Self>, req: &SpawnRequest) -> Vec<Step> {
        let host = req.host();
        let name = self.launch_harness_name(req);
        let on = match host {
            "" => String::new(),
            host => self.outpost_name(host).await,
        };
        let mut steps = Vec::new();
        if !host.is_empty() {
            let label = format!("Reach {on}");
            steps.push(Step::new(STEP_MACHINE, label, StepRun::Machine));
        }
        let checks = !req.is_shell && (!host.is_empty() || !req.from_plugin);
        if checks && !self.makes_bot(req).await {
            let label = match host {
                "" => format!("Check {name}"),
                _ => format!("Check {name} on {on}"),
            };
            steps.push(Step::new(STEP_HARNESS, label, StepRun::Harness));
        }
        if !host.is_empty() && !req.is_shell {
            let label = format!("Sync the Notebook to {on}");
            steps.push(Step::new(STEP_NOTEBOOK, label, StepRun::Notebook));
        }
        if let Some(found) = &req.repository {
            let label = self.repository_step_label(found, host).await;
            steps.push(Step::new(STEP_REPOSITORY, label, StepRun::Repository));
        }
        if let Some(asked) = &req.msg.worktree {
            let unrecorded = self.record_of(req, false).await;
            let launch = self.worktree_launch(req, asked, None, &unrecorded);
            let made = self.launch_worktree_steps(&launch).await;
            let step = |(step, run)| Step {
                step,
                run: StepRun::Worktree(run),
            };
            steps.extend(made.into_iter().map(step));
        }
        steps.push(match req.chat() {
            true => {
                let label = format!("Start the {name} conversation");
                Step::new(STEP_CONVERSATION, label, StepRun::Start)
            }
            false => Step::new(STEP_TERMINAL, format!("Start {name}"), StepRun::Start),
        });
        for step in &mut steps {
            step.step.state = PENDING.into();
        }
        steps
    }

    fn launch_harness_name(&self, req: &SpawnRequest) -> String {
        if req.is_shell {
            return "the shell".into();
        }
        let harness = self.harnesses().find(&req.agent).ok();
        let name = harness.map(|harness| harness.display_name.clone());
        let name = name.filter(|name| !name.is_empty());
        name.unwrap_or_else(|| req.agent.clone())
    }

    async fn record_of(self: &Arc<Self>, req: &SpawnRequest, recorded: bool) -> Recorded {
        Recorded {
            d: self.clone(),
            session: match recorded {
                true => Some(self.spawn_session_record(req).await),
                false => None,
            },
            label: req.chosen_label().into(),
            stored: req.stored(),
        }
    }

    fn worktree_launch<'a>(
        &self,
        req: &'a SpawnRequest,
        asked: &'a LaunchWorktree,
        lease: Option<crate::repositories::checkout_coordinator::CheckoutLease>,
        record: &'a Recorded,
    ) -> WorktreeLaunch<'a> {
        WorktreeLaunch {
            session: &req.msg.id,
            host: req.host(),
            asked,
            found_repository: req.repository.is_some(),
            resumes: req.policy.resumes_launch,
            cwd: req.cwd.clone(),
            worktree: req.worktree.clone().unwrap_or_default(),
            lease,
            record,
        }
    }

    async fn take_worktree_step(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        req: &mut SpawnRequest,
        step: &WorktreeStep,
    ) -> Result<(), Error> {
        let Some(asked) = req.msg.worktree.clone() else {
            return Ok(());
        };
        let record = self.record_of(req, req.recorded).await;
        let lease = req.lease.take();
        let mut launch = self.worktree_launch(req, &asked, lease, &record);
        let taken = Box::pin(self.run_worktree_step(protection, &mut launch, step)).await;
        let WorktreeLaunch {
            cwd,
            worktree,
            lease,
            ..
        } = launch;
        (req.cwd, req.worktree, req.lease) = (cwd, Some(worktree), lease);
        Ok(taken?)
    }

    async fn reach_launch_machine(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        req: &mut SpawnRequest,
    ) -> Result<(), Error> {
        self.outpost_conn(req.host()).await?;
        if !names_home(&req.cwd) {
            return Ok(());
        }
        let asked = attn_protocol::TerminalShellMessage {
            host: req.host().into(),
            ..Default::default()
        };
        let shell: attn_protocol::TerminalShellResult = self.call(ctx, asked).await?;
        let cwd = expand_home(&req.cwd, &shell.home);
        self.resolve_launch_cwd(req, cwd).await
    }

    /// The session starts in this folder now.
    pub async fn resolve_launch_cwd(
        self: &Arc<Self>,
        req: &mut SpawnRequest,
        path: String,
    ) -> Result<(), Error> {
        req.cwd.clone_from(&path);
        req.resolved_cwd = path;
        if !req.recorded {
            return Ok(());
        }
        let session = self.spawn_session_record(req).await;
        let store = &self.store;
        let kept = store.add_checked_unless_teardown(session, req.chosen_label());
        kept.await.map_err(|err| {
            err.context(format!(
                "record the resolved folder of session {}",
                req.msg.id
            ))
        })?;
        let request = golang::json(&req.stored())?;
        Ok(store.set_launch_request(&req.msg.id, &request).await?)
    }

    /// Stores and shows a new session before its steps run, or takes up a stored launch where it was cut.
    pub async fn begin_launch(self: &Arc<Self>, req: &mut SpawnRequest) -> Result<(), Error> {
        if req.policy.resumes_launch {
            return self.take_up_launch(req).await;
        }
        let asked = req.msg.worktree.is_some();
        req.worktree = asked.then(|| self.new_launch_worktree(req.host()));
        req.steps = self.launch_steps(req).await;
        if !req.places_first() {
            return Ok(());
        }
        if !req.chat() {
            self.choose_launch_terminal(req);
        }
        let id = req.msg.id.clone();
        let session = self.spawn_session_record(req).await;
        let stored = async {
            let launch = SessionLaunch {
                request: golang::json(&req.stored())?,
                steps: wire_steps(&req.steps),
            };
            let label = req.chosen_label();
            self.store
                .add_with_launch_unless_teardown(session.clone(), label, launch, Vec::new())
                .await?;
            Ok::<_, Error>(())
        };
        let stored = stored.await;
        stored.map_err(|err| failed(&format!("persist the launch of session {id}"), err))?;
        pausepoint::at(pausepoints::LAUNCH_SESSION_STORED).await;
        req.recorded = true;
        let placement = req.placement.as_ref();
        let requester = req.policy.requester.as_ref();
        let placed = self
            .place_announcing(&session, placement, requester, Some(SESSION_REGISTERED))
            .await;
        match placed {
            Ok(placed) => {
                req.placed = placed;
                Ok(())
            }
            Err(err) => {
                self.discard_spawn_session(&id).await;
                Err(err)
            }
        }
    }

    async fn take_up_launch(self: &Arc<Self>, req: &mut SpawnRequest) -> Result<(), Error> {
        let (stored, was) = self.stored_launch_request(&req.msg.id).await?;
        req.worktree.clone_from(&was.worktree);
        if !was.resolved_cwd.is_empty() {
            req.resolved_cwd.clone_from(&was.resolved_cwd);
            req.cwd.clone_from(&was.resolved_cwd);
        }
        req.recorded = true;
        req.steps = self.launch_steps(req).await;
        adopt(&mut req.steps, &stored.steps);
        let known = |step: &Step| step.step.kind == STEP_REPOSITORY && step.step.state == DONE;
        if let Some(made) = &req.worktree
            && !made.path.is_empty()
            && req.steps.iter().any(known)
        {
            req.cwd.clone_from(&made.path);
        }
        let yolo = |msg: &SpawnSessionMessage| msg.yolo_mode.unwrap_or_default();
        if was.spawn.agent == req.msg.agent && yolo(&was.spawn) == yolo(&req.msg) {
            return Ok(());
        }
        let recorded = self.record_changed_launch(req, was).await;
        let recording = format!("record the changed launch of session {}", req.msg.id);
        recorded.map_err(|err| failed(&recording, err))?;
        self.announce_committed().await;
        Ok(())
    }

    async fn record_changed_launch(
        self: &Arc<Self>,
        req: &SpawnRequest,
        was: LaunchRequest,
    ) -> Result<(), Error> {
        let id = &*req.msg.id;
        let request = golang::json(&LaunchRequest {
            policy: was.policy,
            ..req.stored()
        })?;
        if was.spawn.agent != req.msg.agent {
            let store = &self.store;
            store.set_session_lifetime(id, Lifetime::InTerminal).await?;
        }
        let launch = SessionLaunch {
            request,
            steps: wire_steps(&req.steps),
        };
        let session = self.spawn_session_record(req).await;
        let facts = vec![Event::new(SESSION_LAUNCH_CHANGED, id)];
        self.store
            .add_with_launch_unless_teardown(session, req.chosen_label(), launch, facts)
            .await?;
        Ok(())
    }

    /// Takes the steps that are left. The lease of a worktree lasts until the last one ends.
    pub async fn run_launch(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        protection: &ForegroundProtection,
        req: &mut SpawnRequest,
    ) -> Result<Placed, Error> {
        let protection = protection.during(ctx);
        let last = req.steps.len() - 1;
        for index in 0..last {
            if req.steps[index].step.state == DONE {
                continue;
            }
            if let Err(err) = self.take_launch_step(ctx, &protection, req, index).await {
                return Err(Box::pin(self.fail_launch(req, index, err)).await);
            }
            self.mark_launch_step(req, index, DONE, None).await;
        }
        if let Some(lease) = &req.lease {
            lease.set_kind(LeaseKind::Shared);
        }
        let started = async {
            going(ctx)?;
            self.mark_launch_step(req, last, RUNNING, None).await;
            going(ctx)?;
            Box::pin(self.start_launch_terminal(ctx, req)).await
        };
        match started.await {
            Ok(placed) => Ok(placed),
            Err(err) => Err(Box::pin(self.fail_launch(req, last, err)).await),
        }
    }

    async fn take_launch_step(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        protection: &ForegroundProtection,
        req: &mut SpawnRequest,
        index: usize,
    ) -> Result<(), Error> {
        going(ctx)?;
        self.mark_launch_step(req, index, RUNNING, None).await;
        going(ctx)?;
        match req.steps[index].run.clone() {
            StepRun::Machine => self.reach_launch_machine(ctx, req).await,
            StepRun::Harness => {
                let explicit = deref(&req.msg.executable).trim();
                let (host, agent) = (req.host(), &*req.agent);
                self.require_catalog_agent(ctx, host, agent, req.kind, explicit, req.starts_new)
                    .await
            }
            StepRun::Notebook => Ok(self.notebook_ready(req.host(), &req.profile.id).await?),
            StepRun::Repository => {
                self.find_launch_repository(ctx, req, index).await?;
                let read = WorktreeStep::ReadRepository;
                self.take_worktree_step(protection, req, &read).await
            }
            StepRun::Worktree(step) => self.take_worktree_step(protection, req, &step).await,
            StepRun::Start => Ok(()),
        }
    }

    async fn mark_launch_step(
        &self,
        req: &mut SpawnRequest,
        index: usize,
        state: &str,
        failure: Option<&Error>,
    ) {
        let step = &mut req.steps[index].step;
        let now = rfc3339_nano(self.clock.wall());
        step.state = state.into();
        step.error = failure.map(ToString::to_string);
        match state {
            RUNNING => (step.started_at, step.finished_at) = (Some(now), None),
            _ => step.finished_at = Some(now),
        }
        if req.recorded {
            self.store_launch_step(&req.msg.id, index, step.clone())
                .await;
        }
        if state == RUNNING {
            pausepoint::at(pausepoints::LAUNCH_STEP_RUNNING).await;
            crashpoint::at(CRASH_LAUNCH_STEP_RUNNING).await;
        }
    }

    pub async fn store_launch_step(&self, id: &str, index: usize, step: LaunchStep) {
        let (kind, facts) = (
            step.kind.clone(),
            vec![Event::new(SESSION_LAUNCH_CHANGED, id)],
        );
        let stored = self
            .store
            .set_launch_step(id, index as i64, step, facts)
            .await;
        match stored {
            Ok(()) => self.announce_committed().await,
            Err(err) => self.logf(&format!("launch {id}: record step {kind}: {err}")),
        }
    }

    async fn fail_launch(
        self: &Arc<Self>,
        req: &mut SpawnRequest,
        index: usize,
        failure: Error,
    ) -> Error {
        req.lease = None;
        let id = req.msg.id.clone();
        if !req.recorded {
            if let Some(worktree) = &req.worktree {
                self.remove_dropped_launch_worktree(&id, worktree, req.host())
                    .await;
            }
            return failure;
        }
        if self.sessions.lifecycles().launch_closing(&id) {
            return failure;
        }
        self.mark_launch_step(req, index, FAILED, Some(&failure))
            .await;
        self.keep_or_drop_failed_launch(&id, req.policy.user_started)
            .await;
        failure
    }

    /// The caller holds the session's lease.
    pub async fn fail_launch_before_its_steps(
        self: &Arc<Self>,
        id: &str,
        user_started: bool,
        failure: &Error,
    ) {
        let Some(stored) = self.store.session_launch(id).await else {
            return;
        };
        let mut steps = stored.steps.into_iter().enumerate();
        let Some((index, step)) = steps.find(|(_, step)| step.state != DONE) else {
            return;
        };
        let step = LaunchStep {
            state: FAILED.into(),
            error: Some(failure.to_string()),
            finished_at: Some(rfc3339_nano(self.clock.wall())),
            ..step
        };
        self.store_launch_step(id, index, step).await;
        self.keep_or_drop_failed_launch(id, user_started).await;
    }

    async fn keep_or_drop_failed_launch(self: &Arc<Self>, id: &str, user_started: bool) {
        match user_started {
            true => self.open_failed_launch_turn(id).await,
            false => self.drop_launch_session(id).await,
        }
    }

    async fn open_failed_launch_turn(&self, id: &str) {
        let now = self.clock.wall();
        if let Some(monitor) = self.session_monitor(id) {
            return monitor.open_failed_launch_turn(now).await;
        }
        let stamps = self.store.turn_stamps(id).await;
        let open = stamps.opened_at > stamps.settled_at;
        if !open && self.store.set_turn(id, Some(now), stamps.settled_at).await {
            self.publish_turn_of_launch(id).await;
        }
    }

    async fn settle_failed_launch_turn(&self, id: &str) {
        let now = self.clock.wall();
        if let Some(monitor) = self.session_monitor(id) {
            return monitor.settle_failed_launch_turn(now).await;
        }
        let stamps = self.store.turn_stamps(id).await;
        let open = stamps.opened_at > stamps.settled_at;
        if open && self.store.set_turn(id, stamps.opened_at, Some(now)).await {
            self.publish_turn_of_launch(id).await;
        }
    }

    async fn publish_turn_of_launch(&self, id: &str) {
        self.broadcast_session_state_changed(id).await;
    }

    /// True when a stored launch is gone by this. The caller announces the facts.
    pub async fn end_launch(&self, id: &str, facts: Vec<Event>) -> bool {
        if !self.has_stored_launch(id).await {
            return false;
        }
        let removed = self.store.remove_session_launch(id, facts).await;
        removed.unwrap_or_else(|err| {
            self.logf(&format!("launch {id}: remove the finished launch: {err}"));
            false
        })
    }

    /// Ends the stored launch of a session whose terminal turned out to run.
    pub async fn finish_started_launch(&self, id: &str) {
        let facts = vec![Event::new(SESSION_LAUNCH_CHANGED, id)];
        if self.end_launch(id, facts).await {
            self.mark_session_live(id);
            self.announce_committed().await;
        }
    }

    /// Goes on with every launch that was cut, but for those that a delegation goes on with.
    async fn resume_launches(self: &Arc<Self>) {
        if !self.role.active() {
            return;
        }
        let delegated = match self.store.pending_delegation_operations().await {
            Ok(pending) => pending
                .into_iter()
                .map(|record| record.operation.session_id)
                .collect(),
            Err(err) => {
                self.logf(&format!("resume launches: list pending delegations: {err}"));
                Vec::new()
            }
        };
        for id in self.store.unfinished_launches().await {
            if !self.role.active() {
                return;
            }
            if delegated.contains(&id) {
                continue;
            }
            let (stored, request) = match self.stored_launch_request(&id).await {
                Ok(launch) => launch,
                Err(err) => {
                    self.logf(&format!("resume launch: {err}"));
                    continue;
                }
            };
            if has_failed(&stored.steps) {
                continue;
            }
            let d = self.clone();
            self.spawn_at_home("resumeLaunch", |home| async move {
                if home.err().is_some() {
                    return;
                }
                let Some(run) = d.try_resume_launch(&id).await else {
                    return;
                };
                let (msg, policy) = request.resumed();
                if let Err(err) = Box::pin(d.run_spawn_pipeline(msg, policy, Some(run))).await {
                    d.logf(&format!("resume the launch of session {id}: {err}"));
                }
            });
        }
    }

    pub async fn try_resume_launch(&self, id: &str) -> Option<LaunchRun> {
        self.ensure_lifecycle_seeded(id).await;
        let lifecycles = self.sessions.lifecycles();
        lifecycles.try_resume_launch(self.life.ctx(), id)
    }

    async fn retry_launch_asked(self: Arc<Self>, from: From<Self>, m: RetryLaunchMessage) {
        let retried = self.retry_launch(&m.session_id, m.choices).await;
        let answer = RetryLaunchResultMessage {
            request_id: m.request_id,
            success: retried.is_ok(),
            error: retried.err().map(|err| err.to_string()),
            ..RetryLaunchResultMessage::default()
        };
        self.send_to_client(&from.client, &answer);
    }

    pub async fn retry_launch(
        self: &Arc<Self>,
        id: &str,
        choices: Option<LaunchChoices>,
    ) -> Result<(), Error> {
        self.failed_launch(id).await?;
        let run = self.try_resume_launch(id).await;
        let run = run.ok_or_else(|| format!("the launch of session {id} has not failed"))?;
        if let Ok((_, request)) = self.stored_launch_request(id).await {
            let chosen = choices.as_ref().map(|choices| &*choices.agent);
            let agent = chosen.filter(|agent| !agent.is_empty());
            let agent = agent.unwrap_or(&request.spawn.agent);
            if deref(&request.spawn.host).is_empty() && !agent.is_empty() {
                self.await_harness(self.life.ctx(), agent).await;
            }
        }
        let placed = {
            let maintenance = &self.repositories.maintenance;
            let protection = maintenance
                .protect_from_automatic_cleanup(self.life.ctx())
                .await;
            let _lease = self.lock_session_lifecycle(id).await;
            match self.prepare_retry_launch(&run.ctx, id, choices).await {
                Ok((msg, policy)) => {
                    self.run_spawn_pipeline_locked(&protection, msg, policy, Some(run))
                        .await
                }
                Err(err) => {
                    drop(run);
                    self.settle_launch_phase_after_run(id).await;
                    Err(err)
                }
            }
        };
        self.finish_launch(&placed?).await;
        Ok(())
    }

    async fn prepare_retry_launch(
        &self,
        ctx: &CancelCtx,
        id: &str,
        choices: Option<LaunchChoices>,
    ) -> Result<(SpawnSessionMessage, SpawnPolicy), Error> {
        going(ctx)?;
        self.failed_launch(id).await?;
        let (_, request) = self.stored_launch_request(id).await?;
        self.settle_failed_launch_turn(id).await;
        let (mut msg, policy) = request.resumed();
        if let Some(choices) = choices {
            if choices.agent != msg.agent {
                msg.agent = choices.agent;
                (msg.model, msg.effort, msg.executable) = (None, None, None);
            }
            msg.yolo_mode = choices.yolo_mode;
        }
        Ok((msg, policy))
    }

    async fn failed_launch(&self, id: &str) -> Result<(), Error> {
        let stored = self.store.session_launch(id).await;
        let stored = stored.ok_or_else(|| format!("session {id} has no launch"))?;
        match has_failed(&stored.steps) {
            true => Ok(()),
            false => Err(format!("the launch of session {id} has not failed").into()),
        }
    }

    pub async fn revive_session_for_attach(
        self: &Arc<Self>,
        m: &AttachSessionMessage,
    ) -> Result<(), Error> {
        let (cols, rows) = (m.cols.unwrap_or_default(), m.rows.unwrap_or_default());
        if cols <= 0 || rows <= 0 {
            return Err("revive requires pty geometry".into());
        }
        pausepoint::at(pausepoints::ATTACH_REVIVE_PENDING).await;
        let session = self.terminals.showing(&m.id).unwrap_or_default();
        self.revive_session(&session, cols, rows).await
    }

    /// Starts a session that attn itself asks for, where the launch desktop of its item says. `kind` is automation or crew.
    pub async fn spawn_for_item(
        self: &Arc<Self>,
        msg: SpawnSessionMessage,
        kind: &str,
        item: &str,
    ) -> Result<(), Error> {
        let policy = SpawnPolicy {
            launch_placement: Some(LaunchPlacement {
                kind: kind.into(),
                item_id: item.into(),
                ..LaunchPlacement::default()
            }),
            ..SpawnPolicy::default()
        };
        Box::pin(self.run_spawn_pipeline(msg, policy, None)).await?;
        Ok(())
    }

    /// Has the harness take the folder as trusted, when it asks about folders at all.
    pub async fn trust_folder(&self, agent: &str, kind: &str, folder: &str) -> Result<(), Error> {
        let kind = Kind::read(kind).unwrap_or_default();
        let adapter = self.harnesses().adapter_of(agent, kind);
        match adapter.trust() {
            Some(trust) => trust.trust_folder(folder).await,
            None => Ok(()),
        }
    }

    /// Starts the session's terminal again, as it was started before.
    pub async fn revive_session(
        self: &Arc<Self>,
        id: &str,
        cols: i64,
        rows: i64,
    ) -> Result<(), Error> {
        if let Some(session) = self.store.session(id).await
            && deref(&session.host).is_empty()
        {
            self.await_harness(&CancelCtx::background(), &session.agent)
                .await;
        }
        let placed = self
            .resume_as_member(
                &id.to_string(),
                Box::pin(async {
                    match self.revive_as_stored(id, cols, rows).await? {
                        Again::Placed(placed) => Ok(placed),
                        Again::Command(message, policy) => {
                            self.retry_outpost_command(*message, *policy).await?;
                            Ok(None)
                        }
                    }
                }),
            )
            .await?;
        if let Some(placed) = placed {
            self.finish_launch(&placed).await;
        }
        Ok(())
    }

    async fn revive_as_stored(
        self: &Arc<Self>,
        id: &str,
        cols: i64,
        rows: i64,
    ) -> Result<Again<Option<Placed>>, Error> {
        const LOST: &str = "session not recoverable";
        let maintenance = &self.repositories.maintenance;
        let protection = maintenance
            .protect_from_automatic_cleanup(self.life.ctx())
            .await;
        let _lease = self.lock_session_lifecycle(id).await;
        let phase = self.session_phase(id).await;
        match phase {
            SessionPhase::Closing => return Err("session is closing".into()),
            SessionPhase::Launching => return Err("session is launching".into()),
            SessionPhase::Closed => return Err(LOST.into()),
            _ => {}
        }
        let session = self.store.session(id).await.ok_or(LOST)?;
        if phase == SessionPhase::Live
            || phase == SessionPhase::Hidden && super::session_lifetime::is_chat(&session)
        {
            return Ok(Again::Placed(None));
        }
        if session.state != "recoverable" && !self.server_owns(id).await {
            return Err(LOST.into());
        }
        let intent = self.store.launch_intent(id).await;
        let intent = intent.ok_or("no stored launch intent")?;
        let start = self
            .admit_recorded_start(
                protection.ctx(),
                &session.id,
                deref(&session.host),
                &session.directory,
            )
            .await?;
        let (mut msg, policy) = stored_intent_spawn(&session, intent, start, cols, rows);
        let owed = self.owed_initial_prompt(id);
        if !owed.is_empty() {
            msg.initial_prompt = Some(owed);
        }
        if policy.command.is_some() {
            return Ok(Again::Command(Box::new(msg), Box::new(policy)));
        }
        let placed = self.run_spawn_pipeline_locked(&protection, msg, policy, None);
        Ok(Again::Placed(Some(placed.await?)))
    }

    /// The start that shows a session, whose conversation runs in a server, on a desktop again.
    pub async fn spawn_showing(
        self: &Arc<Self>,
        id: &str,
        cols: i64,
        rows: i64,
    ) -> Result<(SpawnSessionMessage, SpawnPolicy), Error> {
        let session = self.store.session(id).await;
        let intent = self.store.launch_intent(id).await;
        let conversation = self.server_conversation(id).await;
        let (Some(session), Some(intent), false) = (session, intent, conversation.is_empty())
        else {
            return Err(format!("session {id} holds no linked conversation to show").into());
        };
        let background = CancelCtx::background();
        let directory = &session.directory;
        let start = self
            .admit_recorded_start(&background, &session.id, deref(&session.host), directory)
            .await?;
        let (mut msg, mut policy) = stored_intent_spawn(&session, intent, start, cols, rows);
        msg.resume_session_id = Some(conversation);
        policy.launch_placement = Some(super::session_profile::LaunchPlacement::vertical());
        policy.user_started = true;
        Ok((msg, policy))
    }
}

fn git_error(err: &impl ToString) -> attn_git::Error {
    attn_git::Error::new(err.to_string())
}

fn going(ctx: &CancelCtx) -> Result<(), Error> {
    match ctx.err() {
        Some(err) => Err(err.to_string().into()),
        None => Ok(()),
    }
}

/// The start that repeats the session's last one, as its launch intent keeps it.
pub fn stored_intent_spawn(
    session: &Session,
    intent: attn_store::LaunchIntent,
    start: Admission,
    cols: i64,
    rows: i64,
) -> (SpawnSessionMessage, SpawnPolicy) {
    let given = |text: String| (!text.is_empty()).then_some(text);
    let mut msg = SpawnSessionMessage {
        id: session.id.clone(),
        host: session.host.clone(),
        cwd: session.directory.clone(),
        agent: session.agent.clone(),
        kind: Some(session.kind.clone()),
        profile_id: session.profile_id.clone(),
        cols,
        rows,
        yolo_mode: (session.kind != SESSION_KIND_CHAT).then_some(intent.yolo_mode),
        executable: given(intent.executable),
        model: given(intent.model),
        effort: given(intent.effort),
        ..SpawnSessionMessage::default()
    };
    let mut launch = intent.unattended_launch;
    if !launch.is_zero() {
        launch = launch.with_legacy_defaults();
        msg.model = Some(launch.model.clone());
        msg.effort = Some(launch.effort.clone());
        msg.executable = Some(launch.executable.clone());
    }
    let policy = SpawnPolicy {
        unattended_launch: launch,
        approval_route: intent.approval_route,
        preserve_approval_route: true,
        command: intent.command,
        start: Some(start),
        ..SpawnPolicy::default()
    };
    (msg, policy)
}

impl Daemon {
    async fn allow_spawn(&self, selected: &str, m: &SpawnSessionMessage) -> Result<(), Denied> {
        self.require_client_profile(selected, &m.profile_id).await?;
        let owner = self.session_profile_owner(&m.id).await;
        if !owner.is_empty() && owner != selected {
            return Err(Denied {
                reason: format!("session {} belongs to another profile", m.id.trim()),
                refusal: None,
            });
        }
        self.require_session_in_profile(selected, m.spawned_from.as_deref().unwrap_or_default())
            .await?;
        let Some(placement) = &m.placement else {
            return Ok(());
        };
        self.require_desktop_in_profile(selected, deref(&placement.desktop_id))
            .await?;
        self.require_ask_in_profile(selected, deref(&placement.ask_id))
            .await
    }

    fn refuse_retry_launch(
        &self,
        client: &Arc<WsClient>,
        m: &RetryLaunchMessage,
        refusal: &Refusal,
    ) {
        match refusal {
            Refusal::Recovering => {
                self.send_command_error(client, "retry_launch", refusal.reason())
            }
            Refusal::Denied(denied) => {
                let answer = RetryLaunchResultMessage {
                    request_id: m.request_id.clone(),
                    error: Some(denied.reason.to_string()),
                    ..RetryLaunchResultMessage::default()
                };
                self.send_to_client(client, &answer);
            }
        }
    }

    fn refuse_spawn(&self, client: &Arc<WsClient>, m: &SpawnSessionMessage, refusal: &Refusal) {
        match refusal {
            Refusal::Recovering => {
                self.send_command_error(client, "spawn_session", refusal.reason())
            }
            Refusal::Denied(denied) => {
                self.send_to_client(client, &json!({"event": "spawn_result", "id": m.id, "success": false, "error": denied.reason}));
            }
        }
    }
}
