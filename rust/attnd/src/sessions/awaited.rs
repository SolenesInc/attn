use std::sync::Arc;

use attn_adapters::builtinfacts;
use attn_asks::automation::LaunchSpec;
use attn_foundation::command::HandlerError;
use attn_foundation::launchenv::{look_path, merge_environment};
use attn_foundation::protocol::cli_text;
use attn_foundation::who::Actor;
use attn_garden::crew::Member;
use attn_garden::garden::Execution;
use attn_garden::profiles::{self, Code, Desktop, Placement, Profile};
use attn_git::checkout::Admission;
use attn_harness::Error;
use attn_harness::harness::{self, Adapter, Events, Kind, Reach, Request, ResolvedCaller, environ};
use attn_harness::sessionstate::STATE_RECOVERABLE;
use attn_protocol::{Harness, Session, SessionID, SpawnSessionMessage};
use attn_rt::CancelCtx;
use attn_rt::bus::Event;
use attn_rt::files::{self, Fs};
use attn_rt::golang::quote;
use attn_rt::golang::text::{os_error, to_lower};
use attn_store::{SessionClose, SessionExitScreen, StoreError, StoredBot};
use attn_terminals::pty::resolve_command_path;
use serde_json::json;

use super::session_close::SessionTeardown;
use crate::crew::undeclared;
use crate::daemon::Daemon;
use crate::daemon::facts::SESSION_STATE_CHANGED;
use crate::daemon::websocket::WsClient;
use crate::garden::{NoAnswer, ReopenPlan, SeedResumed, WorktreeReturn};
use crate::repositories::worktree_maintenance::ForegroundProtection;

impl Daemon {
    /// Who a harness says a caller is. No harness is converted.
    pub async fn resolve_caller(&self, _caller: &str) -> Option<ResolvedCaller> {
        None
    }

    /// The adapter whose server a credential names.
    pub fn credential_owner(&self, _subject: &str) -> Option<Arc<dyn Adapter>> {
        None
    }

    /// The version of its harness that a session's conversation ran on last, or "".
    pub async fn harness_version(&self, _session: &Session) -> String {
        String::new()
    }

    /// Go's terminalLive.
    pub async fn terminal_live(&self, terminal: &str) -> bool {
        self.backend.terminal_ids().iter().any(|id| *id == terminal)
    }

    pub async fn live_launch_profile(&self, profile: &str) -> Result<Profile, StoreError> {
        let profile = profile.trim();
        if profile.is_empty() {
            let refusal = "missing profile_id: every agent belongs to a profile";
            return Err(StoreError::new(refusal));
        }
        self.store.live_profile(profile).await
    }

    /// The profile that is asked for, or the one that the user used last when none is.
    pub async fn requested_or_recent_profile(&self, profile: &str) -> Result<Profile, StoreError> {
        if profile.trim().is_empty() {
            return self.store.most_recently_used_profile().await;
        }
        self.live_launch_profile(profile).await
    }

    /// Whether the harness of the launch works with nobody there to approve what it does. No plugin brings a harness yet.
    pub async fn accept_unattended_launch(&self, launch: &LaunchSpec) -> Result<(), HandlerError> {
        if launch.driver.is_empty() {
            let choices = self.harness_choices().await;
            let refusal =
                format!("a delegation from a shell names its harness: pass --agent, {choices}");
            return Err(refusal.into());
        }
        let harness = available_harness(&launch.driver)?;
        let Some(facts) = builtinfacts::adapter(&harness.id, Kind::Terminal) else {
            let id = quote(&harness.id);
            return Err(format!("agent {id} does not run in a terminal session").into());
        };
        let prompted = Request {
            initial_prompt: true,
            ..Request::default()
        };
        harness.accept(&facts, &prompted)?;
        let (model, effort) = (&launch.model, &launch.effort);
        self.validate_harness_model_effort(&launch.driver, Kind::Terminal, model, effort)?;
        let unattended = Request {
            auto_approve: true,
            automation_executable: !launch.executable.is_empty(),
            advisor: !launch.advisor.is_empty(),
            ..Request::default()
        };
        harness.accept(&facts, &unattended)
    }

    /// The fact that tells the app to read the session again.
    pub async fn session_state_changed_event(&self, session: &str) -> Event {
        Event::new(SESSION_STATE_CHANGED, session)
    }

    /// Tells whoever links the session by its label that it changed. No projection follows it yet.
    pub async fn link_renamed(&self, _session: &str, _label: &str) {}

    /// The desktop of the profile that a digit, a name or an id means.
    pub async fn resolve_desktop_ref(
        &self,
        profile: &Profile,
        reference: &str,
    ) -> Result<Desktop, StoreError> {
        let name = quote(&profile.name);
        let (_, desktops) = self
            .store
            .profile_arrangement(&profile.id)
            .await
            .map_err(|err| err.context(format!("read the desktops of profile {name}")))?;
        let refusal = match profiles::resolve_desktop_ref(profile, &desktops, reference) {
            Ok(desktop) => return Ok(desktop.clone()),
            Err(refusal) => refusal.into(),
        };
        let elsewhere = match self.store.get_desktop(reference.trim()).await {
            Ok(desktop) if desktop.profile_id != profile.id => desktop,
            _ => return Err(refusal),
        };
        let Ok(owner) = self.store.get_profile(&elsewhere.profile_id).await else {
            return Err(refusal);
        };
        let message = format!(
            "desktop {} belongs to profile {}, not profile {name}; {}",
            elsewhere.id,
            quote(&owner.name),
            profiles::desktop_directory(profile, &desktops)
        );
        Err(profiles::Error::new(Code::CrossProfile, message).into())
    }

    /// Why the session may not close: it is the chat of a bot or of a routine, or a member of the crew is in it.
    pub async fn session_close_error(&self, session: &str) -> Result<(), String> {
        self.bot_or_routine_chat_close_error(session).await?;
        let members = match self.read_crew_members().await {
            Ok(roster) => roster.members,
            Err(err) if undeclared(&err) => return Ok(()),
            Err(err) => {
                self.logf(&format!(
                    "crew: refusing to close session {session} because its crew identity could not be read: {err}"
                ));
                return Err(
                    "crew roster is unavailable; try again before closing this session".into(),
                );
            }
        };
        let mut members = members.into_iter();
        match members.find(|member| member.binding_session == session) {
            Some(Member { name, .. }) => Err(format!(
                "{name} is protected from closing; ask {name} to close first"
            )),
            None => Ok(()),
        }
    }

    async fn bot_or_routine_chat_close_error(&self, session: &str) -> Result<(), String> {
        if !self.bots_on() {
            return Ok(());
        }
        let session = session.to_string();
        let bot = self.store.bot_of_session(&session).await;
        let bot = bot.unwrap_or_else(|err| {
            self.logf(&format!("bots: read the bot of session {session}: {err}"));
            None
        });
        if let Some(StoredBot { bot, .. }) = bot {
            let refusal = format!(
                "{}'s chat closes only when the bot is removed: {{attn bot remove {}}}",
                bot.name, bot.id
            );
            return Err(cli_text(&refusal).into_owned());
        }
        let Some(chat) = self.routine_chat_of_session(&session).await else {
            return Ok(());
        };
        if chat.removed {
            return Ok(());
        }
        let refusal = format!(
            "{}'s routine chat closes only after the routine is removed: {{attn routine remove {}}}",
            chat.name, chat.routine
        );
        Err(cli_text(&refusal).into_owned())
    }

    pub async fn begin_session_close_as_user(
        self: &Arc<Self>,
        session: &str,
        closed: SessionClose,
        client: Option<&Arc<WsClient>>,
    ) -> Result<Option<SessionTeardown>, String> {
        if let Err(err) = self.session_close_error(session).await {
            self.logf(&format!(
                "refusing to close protected session {session}: {err}"
            ));
            return Err(err);
        }
        self.begin_session_close(session, closed, client).await
    }

    /// Starts what shows the session's conversation again, focused, and beside the placement when there is one. Only a
    /// session that `hidden` names needs it.
    pub async fn show_hidden(
        self: &Arc<Self>,
        session: &str,
        _beside: Option<Placement>,
    ) -> Result<(), StoreError> {
        Err(StoreError::new(format!("session {session} is not hidden")))
    }

    pub async fn placement_beside(&self, session: &str) -> Option<Placement> {
        match self.store.session_placement(session).await {
            Ok(placement) => placement,
            Err(err) => {
                self.logf(&format!(
                    "reading the placement of session {session}: {err}"
                ));
                None
            }
        }
    }

    /// Ends the terminals of a session whose folder goes, and closes it for the user. An agent is not drained first, because
    /// none runs here yet.
    pub async fn close_session_of_deleted_worktree(
        self: &Arc<Self>,
        id: &str,
    ) -> Result<(), String> {
        let terminals = self.terminals.of(id);
        if let Err(err) = self.terminate_session_runtime_checked(id, &terminals).await {
            self.logf(&format!(
                "session teardown failed for {id}: requested=SIGTERM error={err}"
            ));
        }
        let closed = SessionClose {
            by: Some(Actor::USER),
            reason: "worktree deleted".into(),
            ..SessionClose::default()
        };
        let teardown = self.begin_session_close(id, closed, None).await?;
        self.finish_session_close(teardown).await;
        Ok(())
    }

    /// The harness's adapter for sessions of that kind. No harness is known yet.
    pub fn adapter(&self, harness: &str, _: Kind) -> Result<Arc<dyn Adapter>, Error> {
        Err(format!("unknown harness {harness}").into())
    }

    /// The harnesses that this machine can run, those of plugins included. None is converted yet.
    pub fn harnesses(&self) -> Vec<harness::Harness> {
        Vec::new()
    }

    /// Takes what a harness reports of a session. No session has a harness yet, so nobody listens.
    pub fn harness_events(&self) -> Option<Arc<dyn Events>> {
        None
    }

    /// The way in which the owner of the run drives the agent. No agent runs here yet.
    pub fn run_route(&self, _agent: &str, _run_owner: &str) -> Option<String> {
        None
    }

    /// The launch that waits for the session's agent to start. No agent is launched yet.
    pub fn claim_launch_watch(&self, _session: &str) -> Option<LaunchWatch> {
        None
    }

    /// Whether an adapter of the harness does not know yet that its program is installed. None for a harness that this
    /// daemon does not know, as it knows none yet.
    pub async fn harness_checking(&self, _: &str) -> Option<bool> {
        None
    }

    pub async fn caller_profile(&self, session: &str) -> Result<String, String> {
        if session.is_empty() {
            let recent = self.store.most_recently_used_profile().await;
            return recent
                .map(|profile| profile.id)
                .map_err(|err| err.to_string());
        }
        let owner = self
            .store
            .session_profile_id(session)
            .await
            .map_err(|err| format!("resolve the profile of calling session {session}: {err}"))?;
        let owner = owner.trim();
        if owner.is_empty() {
            return Err("missing profile_id: every agent belongs to a profile".to_owned());
        }
        let live = self.store.live_profile(owner).await;
        live.map(|profile| profile.id)
            .map_err(|err| err.to_string())
    }

    /// Keeps a session from closing itself while it tends seeds. None can close itself yet.
    /// The AgentTools fact of a harness's adapter.
    pub fn harness_takes_agent_tools(&self, _agent: &str, _kind: Kind) -> bool {
        false
    }

    /// The ToolImages fact of the adapter that a session runs on.
    pub async fn session_shows_tool_images(&self, _session: &str) -> bool {
        false
    }

    /// Go's hasChannel of the adapter of a harness. No harness is converted.
    pub async fn harness_has_channel(&self, _agent: &str, _kind: &str) -> bool {
        false
    }

    pub async fn channel_reach(&self, _session: &str) -> Reach {
        Reach::default()
    }

    /// Go's awaitHarnessUnder. No harness is converted.
    pub async fn await_harness_under(&self, _: &CancelCtx, _agent: &str) {}

    pub async fn refuse_growing_seeds_self_close(
        &self,
        _session: &Session,
        _starting_to_wait: &str,
    ) -> Result<(), HandlerError> {
        Ok(())
    }

    /// Go's admitSessionDirectory. An empty folder is the session's own.
    pub async fn admit_session_directory(
        &self,
        _ctx: &CancelCtx,
        _session: &str,
        _folder: &str,
    ) -> Result<Admission, HandlerError> {
        Err("sessions cannot be reopened yet".into())
    }

    /// Go's reopenSessionRuntime. Only agents reopen, and none runs here yet.
    pub async fn reopen_session_runtime(
        &self,
        _protection: &ForegroundProtection,
        _plan: ReopenPlan,
    ) -> Result<SeedResumed, HandlerError> {
        Err("sessions cannot be reopened yet".into())
    }

    /// Go's sessionHasLiveWorker, for a session of this machine.
    pub async fn session_has_live_worker(&self, id: &str) -> bool {
        let Some(session) = self.store.session(id).await else {
            return false;
        };
        let stopping = self.sessions.lifecycles().tearing_down_set().contains(id);
        if stopping
            || self.sessions.lifecycles().launching_set().contains(id)
            || session.state == STATE_RECOVERABLE
        {
            return false;
        }
        let live = self.backend.terminal_ids().into_iter().collect();
        self.terminals.showing_any(&live).contains(id)
    }

    /// Whether the caller may close the session.
    pub async fn may_act_on_session(&self, caller: &str, target: &Session) -> bool {
        self.require_act_on_session(caller, target, "close")
            .await
            .is_ok()
    }

    /// Go's mayActOnSession: the user, the session itself, the profile's Chief, or a session that the target was delegated
    /// from.
    pub async fn require_act_on_session(
        &self,
        caller: &str,
        target: &Session,
        action: &str,
    ) -> Result<(), HandlerError> {
        let (id, profile) = (&target.id, &target.profile_id);
        if caller.is_empty() || *id == *caller {
            return Ok(());
        }
        let known = self.store.for_profile(profile).session(caller).await;
        if known.is_none() {
            return Err(format!("unknown live session {id}").into());
        }
        if self.chief_of_profile(profile).await.as_deref() == Some(caller)
            || self.in_delegation_chain(caller, profile, id).await
        {
            return Ok(());
        }
        Err(format!(
            "delegation-chain rule: a session may {action} itself or an agent in its delegation chain; the profile's chief may act on any agent. {id} ({}) is outside {caller}'s chain",
            target.label
        )
        .into())
    }

    /// Why the missing worktree of an execution cannot be put back, or None when it can.
    pub async fn worktree_return_refusal(
        &self,
        _execution: &Execution,
        _conversation: &str,
    ) -> std::result::Result<Option<String>, NoAnswer> {
        Err(NoAnswer {
            text: "worktrees cannot be put back yet".into(),
            answered: true,
        })
    }

    /// Puts a worktree back, and answers with the folder to start in.
    pub async fn return_to_worktree(
        &self,
        _ctx: &CancelCtx,
        _back: WorktreeReturn,
    ) -> Result<String, HandlerError> {
        Err("worktrees cannot be put back yet".into())
    }

    /// Why the outpost that a session runs on cannot be reached, or None when it can or the session runs here.
    pub async fn unreachable_session_reason(&self, session: &str) -> Option<String> {
        let host = self.session_machine(session).await?;
        if host == self.store.machine_id() || self.outpost_is_connected(&host).await {
            return None;
        }
        Some(self.outpost_unreachable_reason(&host).await)
    }
}

fn available_harness(id: &str) -> Result<harness::Harness, String> {
    let id = to_lower(id);
    let found = builtinfacts::harness(&id);
    found.ok_or_else(|| format!("agent {} is not available", quote(id.trim())))
}

/// Go's words for why the name leads to no program.
pub fn why_no_executable(fs: &Fs, name: &str) -> String {
    let why = match name.contains('/') {
        false => "executable file not found in $PATH".into(),
        true => match fs.metadata(name) {
            Err(err) => format!("stat {name}: {}", os_error(&err)),
            Ok(info) if info.is_dir() => "is a directory".into(),
            Ok(_) => "permission denied".into(),
        },
    };
    format!("exec: {}: {why}", quote(name))
}

const HARNESSES: [&str; 6] = ["agy", "attnx", "claude", "codex", "opencode", "pi"];

impl Daemon {
    /// The program of that name for the terminals of this machine, or why there is none.
    pub async fn machine_executable(&self, name: &str) -> Result<String, String> {
        let env = merge_environment(&environ(), &self.latest_login_env().await);
        let name = name.trim().to_string();
        files::outside(move |fs| {
            let found = match name.contains('/') {
                true => look_path(fs, &name),
                false => resolve_command_path(fs, &name, &env),
            };
            found.ok_or_else(|| why_no_executable(fs, &name))
        })
        .await
    }

    /// Whether attn runs the harness itself or a connected plugin brings it.
    pub fn knows_harness(&self, id: &str) -> bool {
        HARNESSES.contains(&id) || self.has_driver(id)
    }

    /// Whether the session's agent runs in a terminal or in a chat.
    pub async fn kind_of(&self, session: &str) -> Kind {
        let kind = match self.store.session(session).await {
            Some(session) => Some(session.kind),
            None => {
                let entry = self.store.session_ledger_entry(session).await;
                entry.map(|entry| entry.kind)
            }
        };
        kind.and_then(|kind| Kind::read(&kind))
            .unwrap_or(Kind::Terminal)
    }

    /// Shows a session again when something outside its own record changed what is shown of it.
    pub async fn project_session_state_changed(&self, session: &str) {
        if let Some(session) = self.store.session(session).await {
            let session = self.session_for_broadcast(session).await;
            self.publish_to_profile(
                &session.profile_id,
                &json!({"event": "session_state_changed", "session": session}),
            );
        }
    }

    /// Tells the harnesses that a setting has a new value. None is started yet.
    pub async fn tell_adapters_setting_changed(&self, _: &str) {}
}

impl Daemon {
    /// What the user is told to choose a harness from. None is offered yet.
    pub async fn harness_choices(&self) -> String {
        "one of ".into()
    }

    /// The harnesses that take a delegated task, by their ids. None is looked up yet.
    pub async fn delegation_harnesses(&self) -> Vec<Harness> {
        Vec::new()
    }

    /// Whether the harness takes a model and an effort.
    pub fn validate_harness_model_effort(
        &self,
        agent: &str,
        kind: Kind,
        model: &str,
        effort: &str,
    ) -> Result<(), HandlerError> {
        if model.is_empty() && effort.is_empty() {
            return Ok(());
        }
        let harness = available_harness(agent)?;
        let facts = builtinfacts::adapter(&harness.id, kind).unwrap_or_default();
        let pinned = Request {
            model: !model.is_empty(),
            effort: !effort.is_empty(),
            ..Request::default()
        };
        harness.accept(&facts, &pinned)
    }

    pub async fn rename_session(&self, session: &str, _label: &str) -> Result<(), HandlerError> {
        Err(format!("session {session} cannot be renamed yet").into())
    }
}

/// What a member's session needs of agents. No harness starts one yet, so no member has a session here.
impl Daemon {
    /// Starts a session where the launch desktop of its item says. `kind` is automation or crew.
    pub async fn spawn_for_item(
        self: &Arc<Self>,
        _: SpawnSessionMessage,
        _kind: &str,
        _item: &str,
    ) -> Result<(), HandlerError> {
        Err("this daemon does not start agents yet".into())
    }

    /// Has the harness take the folder as trusted, when it asks about folders at all.
    pub async fn trust_folder(
        &self,
        _agent: &str,
        _kind: &str,
        _folder: &str,
    ) -> Result<(), HandlerError> {
        Ok(())
    }

    /// Whether the chat still runs. Go also asks its monitor, which is not converted.
    pub async fn chat_session_live(&self, id: &str) -> bool {
        let session = self.store.session(id).await;
        session.is_some_and(|session| session.state != STATE_RECOVERABLE)
    }

    /// Starts a member's next session on the harness that it has now, from the letter of the session that it ends. No session
    /// can start here, so the member stays in the one it has.
    pub async fn crew_switch_harness(
        self: &Arc<Self>,
        _: &Member,
        _: &SessionID,
    ) -> Result<SessionID, HandlerError> {
        Err("this daemon does not start agents yet".into())
    }

    /// Starts a session again that a restart of the machine cut off.
    pub async fn revive_session(
        self: &Arc<Self>,
        session: &str,
        _cols: i64,
        _rows: i64,
    ) -> Result<(), HandlerError> {
        Err(format!("session {session} cannot be brought back yet").into())
    }

    /// Ends the program of a session and starts it again in its conversation.
    pub async fn reload_session(
        self: &Arc<Self>,
        session: &str,
        _cols: i64,
        _rows: i64,
    ) -> Result<(), HandlerError> {
        Err(format!("session {session} cannot be reloaded yet").into())
    }
}

/// Why a worktree can never be put back, as opposed to not now.
#[derive(Debug)]
pub struct WorktreeReturnRefused {
    pub reason: String,
}

impl std::fmt::Display for WorktreeReturnRefused {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str(&self.reason)
    }
}

impl std::error::Error for WorktreeReturnRefused {}

pub enum LaunchWatch {}

impl LaunchWatch {
    pub fn settle_started(self) {
        match self {}
    }

    pub fn settle_exit(self, _: SessionExitScreen) {
        match self {}
    }
}
