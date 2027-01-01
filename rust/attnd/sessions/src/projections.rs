use std::collections::HashMap;
use std::sync::Arc;

use attn_foundation::protocol::AGENT_SHELL;
use attn_foundation::setting;
use attn_protocol::{NeedsYou, Session};
use attn_rt::bus::Event;
use attn_rt::golang::{parse_rfc3339, rfc3339_nano};
use attn_rt::pausepoint;
use attn_store::SessionLaunch;
use serde_json::{Map, Value, json};

use crate::launch_request::wire_launch;
use crate::prelude::*;
use attnd_base::daemon::facts::{
    SESSION_ACTIVITY_CHANGED, SESSION_ASSISTANT_WINDOW_CHANGED, SESSION_BRANCH_CHANGED,
    SESSION_CAP_CHANGED, SESSION_CLOSED, SESSION_CONVERSATION_CHANGED, SESSION_COST_CHANGED,
    SESSION_LAUNCH_CHANGED, SESSION_LIVE_CHANGED, SESSION_MODEL_REQUEST_STARTED,
    SESSION_PTY_EXITED, SESSION_PTY_RESIZED, SESSION_PUSH_BELL_CHANGED, SESSION_RECONCILED,
    SESSION_REGISTERED, SESSION_RENAMED, SESSION_REREGISTERED, SESSION_RESPAWNED,
    SESSION_ROUTING_CHANGED, SESSION_STATE_CHANGED, SESSION_TERMINAL_BUILD_CHANGED,
    SESSION_TERMINATED, SESSION_TITLE_CHANGED, SESSION_UNREGISTERED, WORKTREE_SESSIONS_REMOVED,
};
use attnd_base::daemon::features::WHOLE_MACHINE;
use attnd_base::monitor::calls::apply_committed_core;
use attnd_base::pausepoints::SESSIONS_LIST_BUILT;
use attnd_base::repositories::session_pull_requests::SESSION_PULL_REQUEST_CHANGED;
use attnd_base::sessions::launch_request::name_after_repository;
use attnd_base::sessions::projections::SESSIONS_UPDATED;
use attnd_base::terminals::bindings::TERMINAL_BINDINGS_UPDATED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, FirstPart};

const STATE_CHANGED: &str = "session_state_changed";

/// What the app is told of a session's facts.
pub fn register(f: &mut Features) {
    f.snapshot_also_of_machine(SESSIONS_UPDATED, sessions_of);
    f.first_screen_of_client(|d, client| async move {
        let fields = sessions_of(d, client.snapshot_scope()).await?;
        Ok(FirstPart { fields, sent: None })
    });
    f.setting_changed(
        [
            &setting::SESSION_COST_PRICE,
            &setting::SESSION_COST_BILLED_AS,
        ],
        |d, _| async move { d.publish_session_cost_reprices().await },
    );
    let rules = &mut f.projections;
    rules.on(
        [
            SESSION_STATE_CHANGED,
            SESSION_TITLE_CHANGED,
            SESSION_LAUNCH_CHANGED,
            SESSION_CAP_CHANGED,
            SESSION_MODEL_REQUEST_STARTED,
            SESSION_RENAMED,
        ],
        |d, event| async move { d.project_session_view(&event).await },
    );
    rules.on([SESSION_REGISTERED], |d, event| async move {
        #[expect(
            clippy::disallowed_methods,
            reason = "it is a projection: the fact came first"
        )]
        d.broadcast_session("session_registered", &event.subject)
            .await;
        d.project_garden_seeds().await;
    });
    rules.on(
        [
            SESSION_ACTIVITY_CHANGED,
            SESSION_COST_CHANGED,
            SESSION_TERMINAL_BUILD_CHANGED,
            SESSION_CONVERSATION_CHANGED,
            SESSION_PUSH_BELL_CHANGED,
            SESSION_ROUTING_CHANGED,
        ],
        |d, event| async move { d.project_session_state_changed(&event.subject).await },
    );
    rules.on(
        [
            SESSION_REGISTERED,
            SESSION_REREGISTERED,
            SESSION_RESPAWNED,
            SESSION_PTY_EXITED,
            SESSION_CONVERSATION_CHANGED,
            SESSION_LIVE_CHANGED,
            SESSION_CLOSED,
        ],
        |d, event| async move {
            if !d.conversation_shows_in_many_terminals(&event.subject).await {
                d.project_snapshot(SESSIONS_UPDATED).await;
            }
        },
    );
    rules.on(
        [SESSION_PULL_REQUEST_CHANGED, SESSION_REREGISTERED],
        |d, event| async move { d.project_session_state_changed(&event.subject).await },
    );
    rules.on([SESSION_ASSISTANT_WINDOW_CHANGED], |d, event| async move {
        let changed = json!({"event": "session_messages_changed", "session_id": event.subject});
        d.publish_to_session_owner(&event.subject, &changed).await;
    });
    rules.on([SESSION_UNREGISTERED], |d, event| async move {
        if let Some(session) = d.decode_fact::<Value>(&event) {
            #[expect(
                clippy::disallowed_methods,
                reason = "it is a projection: the fact came first"
            )]
            d.publish_session_message(
                session["profile_id"].as_str().unwrap_or_default(),
                &event.subject,
                &json!({"event": "session_unregistered", "session": session}),
            );
        }
        d.project_garden_seeds().await;
    });
    rules.on([SESSION_RESPAWNED], |d, event| async move {
        let respawn: Value = d.decode_fact(&event).unwrap_or_default();
        let terminal = respawn["terminal"].as_str().filter(|id| !id.is_empty());
        let respawned =
            json!({"event": "runtime_respawned", "id": terminal.unwrap_or(&event.subject)});
        d.publish_to_session_owner(&event.subject, &respawned).await;
        d.project_garden_seeds().await;
    });
    rules.on([SESSION_PTY_RESIZED], |d, event| async move {
        let Some(mut resized) = d.decode_fact::<Value>(&event) else {
            return;
        };
        resized["event"] = json!("pty_resized");
        resized["id"] = json!(event.subject);
        let owner = d.terminals.owner(&event.subject);
        let session = owner.unwrap_or_else(|| event.subject.clone());
        d.publish_to_session_owner(&session, &resized).await;
    });
    rules.on(
        [
            SESSION_TERMINATED,
            SESSION_BRANCH_CHANGED,
            SESSION_RECONCILED,
            WORKTREE_SESSIONS_REMOVED,
        ],
        |d, _| async move { d.project_snapshot(SESSIONS_UPDATED).await },
    );
    rules.on(
        [
            SESSION_REGISTERED,
            SESSION_CLOSED,
            SESSION_UNREGISTERED,
            WORKTREE_SESSIONS_REMOVED,
        ],
        |d, _| async move { d.project_snapshot(TERMINAL_BINDINGS_UPDATED).await },
    );
    rules.on([SESSION_CLOSED], |d, event| async move {
        if let Some(entry) = d.decode_fact::<Value>(&event) {
            #[expect(
                clippy::disallowed_methods,
                reason = "it is a projection: the fact came first"
            )]
            d.publish_to_profile(
                entry["profile_id"].as_str().unwrap_or_default(),
                &json!({"event": "session_closed", "session_ledger_entry": entry}),
            );
        }
    });
    rules.on(
        [
            SESSION_REGISTERED,
            SESSION_REREGISTERED,
            SESSION_UNREGISTERED,
            SESSION_ROUTING_CHANGED,
        ],
        |d, event| async move {
            for delegate in d.delegates_below(&event.subject).await {
                d.project_session_state_changed(delegate.as_str()).await;
            }
        },
    );
    rules.on([SESSION_PTY_EXITED], |d, event| async move {
        let Some(exit) = d.decode_fact::<Value>(&event) else {
            return;
        };
        let terminal = exit["terminal"].as_str().filter(|id| !id.is_empty());
        let mut exited = json!({"event": "session_exited", "id": terminal.unwrap_or(&event.subject), "session_id": event.subject, "exit_code": exit["exit_code"]});
        if exit["signal"].as_str().is_some_and(|signal| !signal.is_empty()) {
            exited["signal"] = exit["signal"].clone();
        }
        d.publish_to_session_owner(&event.subject, &exited).await;
    });
}

/// The field is left out when there is no session. An outpost shows those of every profile, and so does a machine to who asks for all of it.
async fn sessions_of(d: Arc<Daemon>, profile: String) -> Result<Map<String, Value>, String> {
    let whole = profile == WHOLE_MACHINE || d.enrollment_status().is_outpost();
    let sessions = d.sessions_shown_in(&profile, whole).await;
    let sessions = d.sessions_for_broadcast(sessions).await;
    pausepoint::at(SESSIONS_LIST_BUILT).await;
    let shown = (!sessions.is_empty()).then(|| ("sessions".into(), json!(sessions)));
    Ok(shown.into_iter().collect())
}

#[methods]
impl Daemon {
    /// The sessions that a client of the profile sees: its own, and those that a check of a home's move holds.
    pub async fn sessions_shown_in(&self, profile: &str, machine_wide: bool) -> Vec<Session> {
        if !machine_wide && profile.is_empty() {
            return Vec::new();
        }
        let mut sessions = self
            .store
            .across_profiles("list sessions for machine-wide or move-check snapshot")
            .sessions("")
            .await;
        sessions.retain(|session| {
            machine_wide
                || session.profile_id.as_str() == profile
                || self.terminals.has_move_check_session(session.id.as_str())
        });
        sessions
    }

    pub async fn session_for_broadcast(&self, session: Session) -> Session {
        self.session_with_core(session, None).await
    }

    async fn session_with_core(
        &self,
        session: Session,
        core: Option<&attn_harness::runtime::RuntimeCore>,
    ) -> Session {
        let launch = self.store.session_launch(session.id.as_str()).await;
        let mut shared = self.conversations_shared_by_live_sessions().await;
        let mut session = self.decorated_session(session, core, launch).await;
        session.conversation_shared_with = shared.remove(&session.id);
        let mut shown = [session];
        self.show_belongings(&mut shown).await;
        let [shown] = shown;
        shown
    }

    pub async fn sessions_for_broadcast(&self, sessions: Vec<Session>) -> Vec<Session> {
        let mut shared = self.conversations_shared_by_live_sessions().await;
        let mut launches = self.store.session_launches().await;
        let mut shown = Vec::with_capacity(sessions.len());
        for session in sessions {
            let launch = launches.remove(&session.id);
            let mut session = self.decorated_session(session, None, launch).await;
            session.conversation_shared_with = shared.remove(&session.id);
            shown.push(session);
        }
        self.show_belongings(&mut shown).await;
        shown
    }

    /// Shows what the sessions belong to: a member of the crew, a bot, an automation, a seed, a delegation and their pull requests.
    async fn show_belongings(&self, sessions: &mut [Session]) {
        self.show_crew_and_bots(sessions).await;
        self.show_dispatches(sessions).await;
        self.show_workers(sessions).await;
        self.show_automations(sessions).await;
        self.show_routings(sessions).await;
        self.show_delegation_roles(sessions).await;
        self.show_push_bells(sessions).await;
        self.show_pull_requests(sessions).await;
    }

    async fn show_crew_and_bots(&self, sessions: &mut [Session]) {
        let chiefs = self.profile_chiefs().await;
        let members = self.crew_members_by_session().await;
        let mut bots = self.bots_by_session().await;
        let routines = self.store.routine_chats().await.unwrap_or_else(|err| {
            self.logf(&format!("routines: read the routine chats: {err}"));
            Vec::new()
        });
        for session in sessions {
            let id = &session.id;
            let leads = !session.profile_id.is_empty()
                && chiefs.get(session.profile_id.as_str()) == Some(id);
            session.chief_of_staff = leads.then_some(true);
            let member = members.get(id);
            session.crew_member = member.map(|member| member.id.clone());
            session.crew_member_name = member.map(|member| member.name.clone());
            session.bot = bots.remove(id.as_str()).map(|bot| bot.id);
            let chat = routines.iter().rfind(|chat| chat.session == *id);
            session.routine = chat.map(|chat| chat.routine);
        }
    }

    async fn show_automations(&self, sessions: &mut [Session]) {
        let dispatches = self.dispatches().await;
        if let [session] = sessions {
            let root = dispatches.root(session.id.as_str());
            let run = self.starting_run(session.id.as_str()).await;
            let queued = match root == session.id {
                true => run.as_ref().is_some_and(|run| run.in_automations_queue),
                false => self.session_in_automations_queue(root.as_str()).await,
            };
            session.automation = run.map(|run| run.provenance);
            session.automations_queue = queued.then_some(true);
            return;
        }
        let runs = self.starting_runs().await;
        for session in sessions {
            let run = runs.get(&session.id);
            session.automation = run.map(|run| run.provenance.clone());
            let first = runs.get(&dispatches.root(session.id.as_str()));
            let queued = first.is_some_and(|run| run.in_automations_queue);
            session.automations_queue = queued.then_some(true);
        }
    }

    async fn show_delegation_roles(&self, sessions: &mut [Session]) {
        let roles = self.store.session_delegation_roles().await;
        let mut roles = roles.unwrap_or_else(|err| {
            self.logf(&format!("session delegation roles: {err}"));
            HashMap::new()
        });
        for session in sessions {
            session.delegation_role = roles.remove(&session.id);
        }
    }

    async fn decorated_session(
        &self,
        mut session: Session,
        core: Option<&attn_harness::runtime::RuntimeCore>,
        launch: Option<SessionLaunch>,
    ) -> Session {
        session.terminal_exit = self.shown_exit(session.id.as_str()).await;
        match core {
            Some(core) => apply_committed_core(&mut session, core),
            None => self.decorate_session_with_monitor_state(&mut session),
        }
        let snoozed = session.turn_snoozed_until.take();
        session.turn_snoozed_until = snoozed.filter(|until| self.snoozing(parse_rfc3339(until)));
        self.decorate_session_with_cost(&mut session).await;
        self.show_shell_title(&mut session);
        self.decorate_session_with_terminal_build(&mut session)
            .await;
        let owes = session.turn_opened_at.is_some() && session.agent != AGENT_SHELL;
        session.turn_opened_at = session.turn_opened_at.filter(|_| owes);
        session.turn_owed = owes.then_some(true);
        if self.on(&setting::QUEUE_V2_ENABLED) {
            session.needs_you = self.needs_you(&session).await;
        }
        self.decorate_session_attention(&mut session);
        session.hidden = self.hidden(session.id.as_str()).await.then_some(true);
        self.decorate_session_fork_offer(&mut session);
        name_after_repository(&mut session, launch.as_ref());
        session.launch = launch.map(wire_launch);
        session
    }

    async fn needs_you(&self, session: &Session) -> Option<NeedsYou> {
        if session.turn_snoozed_until.is_some() {
            return None;
        }
        let held = self.held_asks().await;
        let held = held.get(&session.id).map(Vec::as_slice).unwrap_or_default();
        let owed = session.turn_opened_at.as_deref().and_then(parse_rfc3339);
        let asked = held.iter().filter_map(|ask| ask.since).min();
        let since = [owed, asked].into_iter().flatten().min()?;
        Some(NeedsYou {
            since: rfc3339_nano(since),
            asks: (!held.is_empty()).then(|| held.iter().map(|ask| ask.id.clone()).collect()),
        })
    }

    pub fn show_shell_title(&self, session: &mut Session) {
        if session.agent == AGENT_SHELL {
            let title = self.session_terminal_title(session.id.as_str());
            session.title = title.or(session.title.take());
        }
    }

    pub fn session_terminal_title(&self, session: &str) -> Option<String> {
        let view = self.committed_session_view(session)?;
        Some(view.terminal_title).filter(|title| !title.is_empty())
    }

    async fn decorate_session_with_terminal_build(&self, session: &mut Session) {
        let terminal = self.primary_terminal(session.id.as_str()).await;
        let stale = self.terminals_ready() && self.runs_on_another_build(terminal.as_str());
        session.terminal_build_stale = stale.then_some(true);
    }

    /// The sessions whose conversation other live sessions are in too, with those others.
    async fn conversations_shared_by_live_sessions(
        &self,
    ) -> HashMap<attn_protocol::SessionID, Vec<attn_protocol::SessionID>> {
        let groups = self.store.conversations_open_in_many_sessions().await;
        let mut shared = HashMap::new();
        if groups.is_empty() {
            return shared;
        }
        let live = self.live_sessions().await;
        for mut group in groups {
            group.retain(|session| live.contains(session));
            if group.len() < 2 {
                continue;
            }
            for session in &group {
                let others = group.iter().filter(|other| *other != session);
                shared.insert(session.clone(), others.cloned().collect());
            }
        }
        shared
    }

    async fn publish_to_session_owner(&self, session: &str, message: &Value) {
        match self.store.session_profile_id(session).await {
            #[expect(
                clippy::disallowed_methods,
                reason = "the projections of this file send through it"
            )]
            Ok(owner) => self.publish_session_message(owner.as_str(), session, message),
            Err(err) => self.logf(&format!("the profile of session {session}: {err}")),
        }
    }

    async fn project_session_state_changed(&self, session: &str) {
        #[expect(
            clippy::disallowed_methods,
            reason = "it is a projection: the fact came first"
        )]
        self.broadcast_session(STATE_CHANGED, session).await;
    }

    async fn project_session_view(&self, event: &Event) {
        let Some(core) = self.carried_core(event) else {
            return self.project_session_state_changed(&event.subject).await;
        };
        if let Some(session) = self
            .store
            .across_profiles("project session view update to owner profile")
            .session(&event.subject)
            .await
        {
            let session = self.session_with_core(session, Some(&core)).await;
            #[expect(
                clippy::disallowed_methods,
                reason = "it is a projection: the fact came first"
            )]
            self.publish_session_message(
                session.profile_id.as_str(),
                session.id.as_str(),
                &json!({"event": STATE_CHANGED, "session": session}),
            );
        }
    }

    pub async fn broadcast_session(&self, event: &str, id: &str) {
        if let Some(session) = self
            .store
            .across_profiles("broadcast session update to owner profile")
            .session(id)
            .await
        {
            let session = self.session_for_broadcast(session).await;
            #[expect(
                clippy::disallowed_methods,
                reason = "its callers are held to projections"
            )]
            self.publish_session_message(
                session.profile_id.as_str(),
                session.id.as_str(),
                &json!({"event": event, "session": session}),
            );
        }
    }
}
