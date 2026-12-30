use std::sync::Arc;

use attn_foundation::crashpoint;
use attn_foundation::who::{Actor, Address, Party};
use attn_harness::harness::{Lifetime, RunEndReason};
use attn_machine::jobs::{EnqueueOptions, NewJob, encode};
use attn_protocol::{
    AgentLaunchCloseMessage, KillSessionMessage, Session, TerminalKillMessage, UnregisterMessage,
};
use attn_rt::receive::{
    From, Holds, PartError, Recovery, Refusal, Rules, SocketCaller, within_profile,
};
use attn_rt::socket::Conn;
use attn_rt::{CancelCtx, pausepoint};
use attn_session_monitor::session_lifecycle::{BeginClosing, SessionLease};
use attn_store::{
    AgentDriverReportCursor, SessionClose, SessionClosure, StoreError, default_session_label,
};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::agent_close_machine as machine;
use crate::agent_close_machine::{decode_run, encode_cursor, phase_of};
use crate::prelude::*;
use crate::session_lifetime::is_chat;
use attnd_base::daemon::facts::{
    ASK_CLOSED, BOT_CHANGED, PROFILE_ARRANGEMENT_CHANGED, SESSION_CLOSED, SESSION_TERMINATED,
    SESSION_UNREGISTERED,
};
use attnd_base::daemon::route::Nothing;
use attnd_base::pausepoints;
use attnd_base::repositories::launch_worktree::{DROPPED_KIND, DroppedLaunch};
use attnd_base::sessions::session_close::SessionTeardown;
use attnd_base::terminals::terminal_end::{gone, no_such_terminal, signal_name};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

const SHELL: &str = "shell";

const CRASH_BEFORE_KILL: &str = "session-teardown-before-kill";

const CRASH_LAUNCH_DROPPED: &str = "launch-dropped";

const CRASH_BEFORE_NOTIFICATION: &str = "session-close-before-driver-notification";

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::kill_session,
        Holds,
        within_profile(|d: &Daemon, profile, m: &KillSessionMessage| {
            Box::pin(d.require_session_in_profile(profile, &m.id))
        }),
        Recovery::Refused,
        Rules::default(),
    );
    f.commands.app(
        Daemon::unregister,
        Holds,
        within_profile(|d: &Daemon, profile, m: &UnregisterMessage| {
            Box::pin(d.require_session_in_profile(profile, &m.id))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(Daemon::refuse_unregister),
            ..Rules::default()
        },
    );
    f.commands.socket_conn(
        Daemon::unregister_by_socket,
        within_profile(|d: &Daemon, profile, m: &UnregisterMessage| {
            Box::pin(d.require_session_in_profile(profile, &m.id))
        }),
        Recovery::Served,
    );
}

#[methods]
impl Daemon {
    fn refuse_unregister(&self, client: &Arc<WsClient>, m: &UnregisterMessage, refusal: &Refusal) {
        self.refuse_answering(client, "unregister", &m.request_id, refusal);
        self.answer_session_close(client, &m.id, Some(refusal.reason()));
    }

    /// Refuses a command that waits for a command_outcome only when it carries a request id.
    pub fn refuse_answering(
        &self,
        client: &Arc<WsClient>,
        cmd: &str,
        request_id: &Option<String>,
        refusal: &Refusal,
    ) {
        let answered = matches!(refusal, Refusal::Denied(_))
            && self.answer_command(client, request_id.as_deref(), Err(refusal.reason()));
        if !answered {
            self.send_command_error(client, cmd, refusal.reason());
        }
    }

    pub fn answer_session_close(&self, client: &Arc<WsClient>, id: &str, refusal: Option<&str>) {
        let mut answer = json!({"event": "session_close_result", "session_id": id, "accepted": refusal.is_none()});
        if let Some(refusal) = refusal {
            answer["error"] = json!(refusal);
        }
        self.send_to_client(client, &answer);
    }

    pub async fn unregister(self: Arc<Self>, from: From<Self>, m: UnregisterMessage) {
        if self.session_host(&m.id).await.is_empty() {
            self.close_for_client(&from.client, m).await;
            return;
        }
        let (d, client, id) = (self.clone(), from.client.clone(), m.id.clone());
        let work = async move {
            if let Some(ended) = d.close_for_client(&client, m).await {
                ended.cancelled().await;
            }
        };
        self.beside_in_order_of(&from.client, &id, work).await;
    }

    async fn close_for_client(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        m: UnregisterMessage,
    ) -> Option<CancellationToken> {
        let id = m.id.trim();
        self.logf(&format!("Unregistering session {id} via WebSocket"));
        let by = match m.closed_by.as_deref().unwrap_or_default().trim() {
            "" | "user" => Actor::USER,
            session => Party::session(session).actor(),
        };
        let closed = SessionClose {
            by: Some(by),
            reason: m.close_reason.unwrap_or_default().trim().to_string(),
            ..SessionClose::default()
        };
        let closing = self.begin_session_close_as_user(id, closed, Some(client));
        match closing.await {
            Ok(teardown) => {
                self.answer_session_close(client, id, None);
                self.answer_command(client, m.request_id.as_deref(), Ok(()));
                self.finish_session_close(teardown).await
            }
            Err(err) => {
                let err = err.to_string();
                if !self.answer_command(client, m.request_id.as_deref(), Err(&err)) {
                    self.send_command_error(client, "unregister", &err);
                }
                self.answer_session_close(client, id, Some(&err));
                None
            }
        }
    }

    async fn unregister_by_socket(
        self: Arc<Self>,
        caller: SocketCaller,
        m: UnregisterMessage,
        mut conn: Conn,
    ) {
        let by = match &*caller.session {
            "" => Actor::USER,
            session => Party::session(session).actor(),
        };
        let closed = SessionClose {
            by: Some(by),
            ..SessionClose::default()
        };
        let begun = Box::pin(self.begin_session_close(&m.id, closed, None))
            .await
            .map_err(|err| format!("close session: {err}"));
        let answer = match &begun {
            Ok(_) => json!({"ok": true}),
            Err(err) => json!({"ok": false, "error": err}),
        };
        let _ = conn.send(&answer).await;
        if let Ok(teardown) = begun {
            self.finish_session_close(teardown).await;
        }
    }

    /// Says when the session has ended. None when nothing is left to end.
    pub async fn finish_session_close(
        self: &Arc<Self>,
        teardown: Option<SessionTeardown>,
    ) -> Option<CancellationToken> {
        match teardown {
            Some(teardown) => Some(self.terminate_session_async(teardown, libc::SIGTERM).await),
            None => None,
        }
    }

    /// As `begin_session_close`, for the user, who may not close a session that a member or a bot lives in.
    pub async fn begin_session_close_as_user(
        self: &Arc<Self>,
        id: &str,
        closed: SessionClose,
        client: Option<&Arc<WsClient>>,
    ) -> Result<Option<SessionTeardown>, PartError> {
        if let Err(err) = self.session_close_error(id).await {
            self.logf(&format!("refusing to close protected session {id}: {err}"));
            return Err(err);
        }
        self.begin_session_close(id, closed, client).await
    }

    /// None when nothing is left to end.
    /// When `id` belongs to a linked family, closes the main session first (so a teardown
    /// failure never strands half-closed subagents) and then closes every open linked subagent
    /// while leaving independent delegations untouched.
    pub async fn begin_session_close(
        self: &Arc<Self>,
        id: &str,
        closed: SessionClose,
        client: Option<&Arc<WsClient>>,
    ) -> Result<Option<SessionTeardown>, PartError> {
        let main_id = self.store.family_main_session_id(id).await;
        let open_children = self.store.open_session_links_for_main(&main_id).await;
        if main_id == id && open_children.is_empty() {
            return self.begin_single_session_close(id, closed, client).await;
        }
        let teardown = if self
            .store
            .across_profiles(
                "the caller's profile was already checked on the session, and a linked family belongs to one profile",
            )
            .session(&main_id)
            .await
            .is_some()
        {
            self.begin_single_session_close(&main_id, closed.clone(), client)
                .await?
        } else {
            None
        };
        self.close_open_linked_subagents(&main_id, &closed, client)
            .await;
        Ok(teardown)
    }

    async fn close_open_linked_subagents(
        self: &Arc<Self>,
        main_id: &str,
        closed: &SessionClose,
        client: Option<&Arc<WsClient>>,
    ) {
        for link in self.store.open_session_links_for_main(main_id).await {
            if let Err(err) = self
                .close_linked_subagent_member(&link.session_id, closed.clone(), client)
                .await
            {
                self.logf(&format!(
                    "close linked subagent {} for {main_id}: {err}",
                    link.session_id
                ));
            }
        }
    }

    async fn begin_single_session_close(
        self: &Arc<Self>,
        id: &str,
        closed: SessionClose,
        client: Option<&Arc<WsClient>>,
    ) -> Result<Option<SessionTeardown>, PartError> {
        let Some(lease) = self.acquire_session_close_lock(id, &closed).await else {
            return Ok(None);
        };
        let teardown = Box::pin(self.prepare_session_teardown_locked(id, lease)).await?;
        Box::pin(self.commit_session_close(teardown, closed, client))
            .await
            .map(Some)
    }

    async fn close_linked_subagent_member(
        self: &Arc<Self>,
        id: &str,
        closed: SessionClose,
        client: Option<&Arc<WsClient>>,
    ) -> Result<(), PartError> {
        let terminals = self.terminals.of(id);
        self.close_session_record(id, closed).await?;
        if let Some(client) = client {
            for terminal in &terminals {
                self.detach_session(client, terminal).await;
            }
        }
        self.mark_session_closed(id);
        Ok(())
    }

    /// As `begin_session_close`, but only the record closes when the machine that runs the session is out of reach.
    pub async fn begin_session_close_or_abandon(
        self: &Arc<Self>,
        id: &str,
        closed: SessionClose,
    ) -> Result<Option<SessionTeardown>, PartError> {
        let begun = self.begin_session_close(id, closed.clone(), None).await;
        match begun {
            Err(err) if self.outpost_unreachable(&err) => {
                let main_id = self.store.family_main_session_id(id).await;
                self.close_session_record(&main_id, closed.clone()).await?;
                self.mark_session_closed(&main_id);
                for link in self.store.open_session_links_for_main(&main_id).await {
                    self.close_session_record(&link.session_id, closed.clone())
                        .await?;
                    self.mark_session_closed(&link.session_id);
                }
                Ok(None)
            }
            begun => begun,
        }
    }

    pub async fn commit_session_close(
        self: &Arc<Self>,
        teardown: SessionTeardown,
        closed: SessionClose,
        client: Option<&Arc<WsClient>>,
    ) -> Result<SessionTeardown, PartError> {
        if let Err(err) = self.close_session(&teardown.id, closed).await {
            self.cancel_session_teardown(teardown).await;
            return Err(err);
        }
        if let Some(client) = client {
            for terminal in &teardown.terminals {
                self.detach_session(client, terminal).await;
            }
        }
        if let Some(session) = &teardown.session {
            #[expect(
                clippy::disallowed_methods,
                reason = "the app is told once the terminals have ended"
            )]
            self.publish_fact(SESSION_TERMINATED, &session.id).await;
        }
        Ok(teardown)
    }

    pub async fn prepare_session_teardown_locked(
        self: &Arc<Self>,
        id: &str,
        lease: SessionLease,
    ) -> Result<SessionTeardown, PartError> {
        if self.session_live(id).await {
            self.require_session_host(id).await?;
        }
        let session = self
            .store
            .across_profiles("load session for teardown preparation")
            .session(id)
            .await;
        if let Some(session) = &session
            && let Err(err) = self.capture_session_snapshot(session).await
        {
            self.logf(&format!(
                "garden: preserving execution {id} before session removal: {err}"
            ));
        }
        let mut prepared = None;
        match &session {
            Some(session) if session.agent == SHELL => {
                if let Some(monitor) = self.session_monitor(id) {
                    monitor.mark_forced_stop();
                }
            }
            Some(_) if self.unreachable_session_host(id).await.is_none() => {
                let asked = phase_of(id, machine::PREPARE);
                prepared = self.agent_close_call(asked).await?.driver;
            }
            _ => {}
        }
        let retired = decode_run(prepared.as_deref())?;
        let retired = AgentDriverReportCursor {
            plugin_name: retired.owner,
            run_id: retired.id,
            seq: retired.sequence,
            route: retired.route,
            ..AgentDriverReportCursor::default()
        };
        let terminal = self.primary_terminal(id).await;
        let run = self
            .store
            .prepare_session_teardown(id, &terminal, retired, self.clock.wall())
            .await;
        let run = match run {
            Ok(run) => run,
            Err(err) => {
                let cancel = AgentLaunchCloseMessage {
                    driver: prepared,
                    ..phase_of(id, machine::CANCEL)
                };
                let _ = self.agent_close_call(cancel).await;
                return Err(err.into());
            }
        };
        pausepoint::at(pausepoints::SESSION_TEARDOWN_PREPARED).await;
        Ok(SessionTeardown {
            id: id.into(),
            session,
            terminals: self.terminals.of(id),
            run,
            lease,
        })
    }

    pub async fn cancel_session_teardown(self: &Arc<Self>, teardown: SessionTeardown) {
        let id = &*teardown.id;
        let session = self
            .store
            .across_profiles("check session kind when cancelling teardown")
            .session(id)
            .await;
        if session.is_some_and(|session| session.agent == SHELL) {
            if let Some(monitor) = self.session_monitor(id) {
                monitor.clear_forced_stop();
            }
        } else {
            let cancel = AgentLaunchCloseMessage {
                driver: encode_cursor(&teardown.run).ok(),
                ..phase_of(id, machine::CANCEL)
            };
            if let Err(err) = self.agent_close_call(cancel).await {
                self.logf(&format!("cancel machine teardown: {err}"));
            }
        }
        if let Err(err) = self.store.cancel_session_teardown(id).await {
            self.logf(&format!("cancel session teardown failed for {id}: {err}"));
        }
    }

    async fn close_session(
        self: &Arc<Self>,
        id: &str,
        closed: SessionClose,
    ) -> Result<(), PartError> {
        let store = self
            .store
            .across_profiles("load session during close drain");
        let session = store.session(id).await;
        let shell = session.as_ref().is_some_and(|row| row.agent == SHELL);
        if shell || self.unreachable_session_host(id).await.is_some() {
            self.close_session_record(id, closed).await?;
            return Ok(());
        }
        self.drain_agent_before_close(id).await?;
        let session = store.session(id).await;
        let in_server = self.lifetime(id).await == Lifetime::InServer;
        let known = session.is_some();
        let releasing = session
            .filter(|_| in_server)
            .map(|session| (self.begin_session_release(id), session));
        let closure = self.close_session_record(id, closed).await?;
        let mut committed = phase_of(id, machine::COMMITTED);
        if known && !self.session_host(id).await.is_empty() {
            match self.store.home().session_copy(id).await {
                Ok(rows) => committed.copy = Some(rows),
                Err(err) => self.logf(&format!("build close copy for {id}: {err}")),
            }
        }
        if let Err(err) = self.agent_close_call(committed).await {
            self.logf(&format!("machine close: {err}"));
        }
        let Some((release, session)) = releasing else {
            return Ok(());
        };
        let keeps_log = closure.as_ref().is_some_and(|closure| closure.keeps_log);
        let mut released = closure.map(|closure| closure.released_conversation);
        let d = self.clone();
        self.life.go("linkAfterSessionClose", async move {
            pausepoint::at(pausepoints::SESSION_CLOSE_RELEASING).await;
            let _lifecycle = d.lock_session_lifecycle(&session.id).await;
            let conversation = released.take().unwrap_or_default();
            let machine = d.machine_id_of(session.host.as_deref().unwrap_or_default());
            let holders = d
                .store
                .open_sessions_holding_on_host(&machine, &conversation);
            let held = !holders.await.is_empty();
            let asked = AgentLaunchCloseMessage {
                agent: Some(session.agent),
                kind: Some(session.kind),
                profile: Some(session.profile_id),
                conversation: Some(if held { String::new() } else { conversation }),
                keeps_log: Some(keeps_log).filter(|keeps| *keeps),
                ..phase_of(&session.id, machine::RELEASED)
            };
            if let Err(err) = d.agent_close_call(asked).await {
                d.logf(&format!("machine close release: {err}"));
            }
            drop(release);
            pausepoint::at(pausepoints::SESSION_CLOSE_RELEASED).await;
        });
        Ok(())
    }

    async fn close_session_record(
        self: &Arc<Self>,
        id: &str,
        mut closed: SessionClose,
    ) -> Result<Option<SessionClosure>, StoreError> {
        closed.bot_removed = BOT_CHANGED.into();
        let store = self
            .store
            .across_profiles("load session record and open asks for close");
        let session = store.session(id).await;
        if let Some(session) = &session
            && is_chat(session)
        {
            let bot = self.bot_of_worker(id).await;
            closed.keeps_log_for = bot.map(|bot| bot.id).unwrap_or_default();
            if self.store.session_link(id).await.is_some()
                || !self.store.session_links_for_main(id).await.is_empty()
            {
                closed.keeps_log = true;
            }
        }
        if let Some(session) = session.as_ref().filter(|row| row.agent == SHELL) {
            let titled = self.session_terminal_title(id);
            closed.fallback_label =
                titled.unwrap_or_else(|| default_session_label(&session.directory, id));
        }
        let mut asked = store.open_asks_from(&id.into()).await?;
        let commit = async {
            let now = self.clock.wall();
            let closing = self
                .store
                .close_session(id, closed.clone(), now, ASK_CLOSED);
            let closure = closing.await?;
            self.end_delegation_of_closed(id, &closed).await;
            let went: &[String] = closure.as_ref().map_or(&[], |closure| &closure.asks);
            asked.retain(|ask| !ask.bot.is_empty() && went.contains(&ask.id));
            self.tell_worker_of_closed_asks(id, &asked).await;
            Ok(closure)
        };
        self.record_session_close(id, session.as_ref(), commit)
            .await
    }

    /// Runs the write that closes the session, between what must be read before it and what must be told after it.
    pub async fn record_session_close(
        self: &Arc<Self>,
        id: &str,
        closing: Option<&Session>,
        commit: impl Future<Output = Result<Option<SessionClosure>, StoreError>>,
    ) -> Result<Option<SessionClosure>, StoreError> {
        let terminals = self.terminals.of(id);
        let placed_in = self.profile_placed_in(id).await;
        if let Some(session) = self
            .store
            .across_profiles("capture session snapshot before close")
            .session(id)
            .await
            && let Err(err) = self.capture_session_snapshot(&session).await
        {
            self.logf(&format!(
                "garden: preserving execution {id} before closing it: {err}"
            ));
        }
        self.kick_inbox(&Address::session(id));
        if let Some(monitor) = self.session_monitor(id) {
            monitor.stop_wake();
        }
        let closure = match commit.await {
            Ok(closure) => closure,
            Err(err) => {
                self.logf(&format!("close session {id}: {err}"));
                self.announce_unplacement(id, placed_in).await;
                return Err(err);
            }
        };
        self.sessions.fork_offers.end(id);
        let mut unregistered = None;
        if let Some(session) = closing {
            let keeps_log = closure.as_ref().is_some_and(|closure| closure.keeps_log);
            if !keeps_log {
                self.forget_session_pictures(session).await;
            }
            unregistered = Some(self.session_for_broadcast(session.clone()).await);
        }
        let pending = self
            .session_monitor(id)
            .and_then(|monitor| monitor.pending_conversation());
        if pending.is_none() {
            self.forget_monitor(id).await;
        }
        if let Some(closure) = &closure {
            self.announce_closed_asks(&closure.asks).await;
            for terminal in &terminals {
                self.terminals.forget_title(terminal);
            }
            let profile = closing.map_or("", |session| &session.profile_id);
            self.queue_conversation_keep_for(profile).await;
            self.invalidate_garden_seed_parties("session close").await;
            if let Some(mut entry) = self
                .store
                .across_profiles("read ledger entry for session closed fact")
                .session_ledger_entry(id)
                .await
            {
                self.decorate_ledger_entry_with_usage(&mut entry).await;
                #[expect(
                    clippy::disallowed_methods,
                    reason = "the payload is read after the close"
                )]
                self.publish_fact_with(SESSION_CLOSED, id, &entry).await;
            }
        }
        if let Some(session) = unregistered {
            #[expect(
                clippy::disallowed_methods,
                reason = "the app is told once the terminals are forgotten"
            )]
            self.publish_fact_with(SESSION_UNREGISTERED, id, &session)
                .await;
        }
        self.release_crew_binding_if_session(id).await;
        self.close_session_surfaces(id).await;
        self.announce_unplacement(id, placed_in).await;
        Ok(closure)
    }

    /// Refuses a session that is launching or closing, where a close by the user ends the launch.
    pub async fn prepare_session_teardown(
        self: &Arc<Self>,
        id: &str,
    ) -> Result<SessionTeardown, PartError> {
        let lease = self.acquire_session_teardown_lock(id).await?;
        self.prepare_session_teardown_locked(id, lease).await
    }

    async fn profile_placed_in(&self, id: &str) -> Option<String> {
        let placement = self
            .store
            .across_profiles("read profile of closing session placement")
            .session_placement(id)
            .await
            .ok()
            .flatten()?;
        Some(placement.profile_id)
    }

    /// Tells of the profile whose desktop the session was on, once the session is on none.
    async fn announce_unplacement(&self, id: &str, profile: Option<String>) {
        let Some(profile) = profile else { return };
        if let Ok(None) = self
            .store
            .across_profiles("check whether closing session left its placement")
            .session_placement(id)
            .await
        {
            #[expect(
                clippy::disallowed_methods,
                reason = "whether the session left its place is read after the close"
            )]
            self.publish_fact(PROFILE_ARRANGEMENT_CHANGED, &profile)
                .await;
        }
    }

    pub async fn discard_spawn_session(self: &Arc<Self>, id: &str) {
        self.discard_session_followed_by(id, None).await;
    }

    /// False when the session stays, and then the job was not saved either.
    async fn discard_session_followed_by(
        self: &Arc<Self>,
        id: &str,
        following: Option<NewJob>,
    ) -> bool {
        let session = self
            .store
            .across_profiles("load session being discarded")
            .session(id)
            .await;
        let in_server = self.lifetime(id).await == Lifetime::InServer;
        let removed = self
            .store
            .remove_session_followed_by(id, "", following)
            .await
            .is_some();
        self.forget_monitor(id).await;
        self.mark_session_closed(id);
        if let Some(session) = session.filter(|_| in_server) {
            let d = self.clone();
            self.life.go("linkReleasedAfterSpawnDiscard", async move {
                d.harness_released(&session.agent, &session.profile_id)
                    .await;
            });
        }
        removed
    }

    /// The job that throws away the worktree of a launch. None when the launch has none.
    async fn dropped_launch_job(&self, id: &str, profile: &str) -> Option<NewJob> {
        let (_, request) = self.stored_launch_request(id).await.ok()?;
        let dropped = DroppedLaunch {
            machine: self.store.machine_id().into(),
            session: id.into(),
            profile: profile.into(),
            host: request.spawn.host.clone().unwrap_or_default(),
            worktree: request.worktree?,
        };
        let payload = encode(&dropped).map_err(|err| {
            self.logf(&format!("launch {id}: keep what to remove of it: {err}"));
        });
        let options = EnqueueOptions {
            payload: payload.ok()?,
            ..EnqueueOptions::default()
        };
        Some(NewJob::new(DROPPED_KIND, options))
    }

    /// A session whose terminal never started leaves no closed session behind.
    pub async fn drop_launch_session(self: &Arc<Self>, id: &str) {
        let mut unregistered = None;
        let mut profile = String::new();
        if let Some(session) = self
            .store
            .across_profiles("load dropped launch session for broadcast")
            .session(id)
            .await
        {
            profile.clone_from(&session.profile_id);
            unregistered = Some(self.session_for_broadcast(session).await);
        }
        let job = self.dropped_launch_job(id, &profile).await;
        let placed_in = self.profile_placed_in(id).await;
        let runner = self.jobs.runner();
        let followed = job
            .as_ref()
            .zip(runner.as_ref())
            .map(|(job, runner)| runner.follow(&job.id));
        let removed = self.discard_session_followed_by(id, job).await;
        crashpoint::at(CRASH_LAUNCH_DROPPED).await;
        if let Some(runner) = &runner {
            runner.wake();
        }
        self.announce_unplacement(id, placed_in).await;
        if let Some(followed) = followed.filter(|_| removed) {
            followed.ended().await;
        }
        if let Some(session) = unregistered {
            #[expect(
                clippy::disallowed_methods,
                reason = "the app is told once the dropped worktree is gone"
            )]
            self.publish_fact_with(SESSION_UNREGISTERED, id, &session)
                .await;
        }
    }

    /// Takes up a close that the store holds and that the daemon was stopped in. None when there is none, or when it already
    /// goes on.
    pub async fn resume_session_teardown(self: &Arc<Self>, id: &str) -> Option<SessionTeardown> {
        let lease = self.lock_session_lifecycle(id).await;
        if self.session_teardown_in_flight(id) {
            return None;
        }
        let now = self.clock.wall();
        let run = match self.store.prepare_existing_session_teardown(id, now).await {
            Ok(run) => run?,
            Err(err) => {
                self.logf(&format!("session teardown recovery failed for {id}: {err}"));
                return None;
            }
        };
        let session = self
            .store
            .across_profiles("load session during teardown recovery")
            .session(id)
            .await;
        let mut terminals = self.terminals.of(id);
        if terminals.is_empty() && !run.terminal_id.is_empty() {
            terminals.push(run.terminal_id.clone());
        }
        let closed = SessionClose {
            by: Some(Actor::ATTN),
            ..SessionClose::default()
        };
        if let Err(err) = self.close_session(id, closed.clone()).await {
            self.logf(&format!(
                "session teardown recovery close failed for {id}: {err}"
            ));
            return None;
        }
        self.close_open_linked_subagents(id, &closed, None).await;
        Some(SessionTeardown {
            id: id.into(),
            session,
            terminals,
            run,
            lease,
        })
    }

    /// Ends a close that was taken up and whose terminals no longer run.
    pub async fn finish_resumed_teardown(self: &Arc<Self>, teardown: SessionTeardown) -> bool {
        let id = &*teardown.id;
        let told = self
            .notify_run_closed(id, &teardown.run, libc::SIGTERM)
            .await;
        if told {
            self.store.clear_session_intentional_close(id).await;
            self.mark_session_closed(id);
        }
        told
    }

    pub async fn terminate_session_async(
        self: &Arc<Self>,
        teardown: SessionTeardown,
        signal: i32,
    ) -> CancellationToken {
        let SessionTeardown {
            id,
            session,
            terminals,
            run,
            lease,
        } = teardown;
        let closing = self.sessions.lifecycles().begin_closing(&id);
        drop(lease);
        let closing = match closing {
            Ok(BeginClosing::Begun(closing)) => closing,
            Ok(BeginClosing::Already(done)) => return done,
            Err(err) => {
                self.logf(&format!("session teardown begin closing {id}: {err}"));
                let ended = CancellationToken::new();
                ended.cancel();
                return ended;
            }
        };
        let done = closing.done();
        let served = match session {
            Some(session) if self.lifetime(&id).await == Lifetime::InServer => Some(session),
            _ => None,
        };
        let d = self.clone();
        let terminate = async move {
            crashpoint::at(CRASH_BEFORE_KILL).await;
            pausepoint::at(pausepoints::SESSION_TEARDOWN_KILLING).await;
            let ended = d
                .terminate_session_runtime_checked(&id, &terminals, signal)
                .await;
            match ended {
                Err(err) => {
                    let requested = signal_name(signal);
                    d.logf(&format!(
                        "session teardown failed for {id}: requested={requested} error={err}"
                    ));
                    for terminal in &terminals {
                        let _ = d.remove_pty_session(terminal).await;
                    }
                }
                Ok(()) => {
                    if d.notify_run_closed(&id, &run, signal).await {
                        d.store.clear_session_intentional_close(&id).await;
                    }
                }
            }
            drop(closing);
            pausepoint::at(pausepoints::SESSION_TEARDOWN_FINISHED).await;
        };
        if let Err(refused) = self
            .life
            .go_or_hand_back("terminateSessionAsync", terminate)
        {
            refused.await;
        }
        if let Some(session) = served {
            let (d, done) = (self.clone(), done.clone());
            self.life.go("linkReleasedAfterClose", async move {
                done.cancelled().await;
                d.harness_released(&session.agent, &session.profile_id)
                    .await;
            });
        }
        done
    }

    /// Tells the harness that the run its session closed with has ended. False when that has to be tried again.
    pub async fn notify_run_closed(
        self: &Arc<Self>,
        id: &str,
        run: &AgentDriverReportCursor,
        signal: i32,
    ) -> bool {
        let run_id = &run.run_id;
        if run_id.is_empty() {
            return true;
        }
        crashpoint::at(CRASH_BEFORE_NOTIFICATION).await;
        let claimed = self.store.claim_session_teardown_driver_run(id, run_id);
        match claimed.await {
            Ok(true) => {}
            Ok(false) => return true,
            Err(err) => {
                self.logf(&format!(
                    "plugin session close claim failed: session={id} run={run_id} error={err}"
                ));
                return false;
            }
        }
        if run.terminal_id.is_empty() {
            self.logf(&format!(
                "plugin session close: legacy teardown has no terminal: session={id} run={run_id}"
            ));
            return true;
        }
        let entry = self
            .store
            .across_profiles("read closed session agent for run end notification")
            .session_ledger_entry(id)
            .await;
        let notify = AgentLaunchCloseMessage {
            agent: Some(entry.map(|entry| entry.agent).unwrap_or_default()),
            terminal_id: Some(run.terminal_id.clone()),
            driver: encode_cursor(run).ok(),
            signal: Some(signal_name(signal).into()),
            ..phase_of(id, machine::NOTIFY)
        };
        if let Err(err) = self.agent_close_call(notify).await {
            self.logf(&format!("notify machine teardown: {err}"));
            return false;
        }
        true
    }

    pub async fn terminate_session_runtime_checked(
        self: &Arc<Self>,
        id: &str,
        terminals: &[String],
        signal: i32,
    ) -> Result<(), PartError> {
        let ctx = CancelCtx::background();
        for terminal in terminals {
            let kill = TerminalKillMessage {
                terminal_id: terminal.clone(),
                signal: signal_name(signal).into(),
                ending_session_id: Some(id.into()),
                ..TerminalKillMessage::default()
            };
            let killed: Result<Nothing, _> = self.call(&ctx, kill).await;
            match killed {
                Err(err) if !no_such_terminal(&err) => {
                    return Err(format!("kill terminal {terminal}: {err}").into());
                }
                _ => {}
            }
        }
        if let Some(monitor) = self.session_monitor(id) {
            monitor.stop_transcript_watchers();
        }
        for terminal in terminals {
            match self.remove_terminal_runtime(&ctx, terminal).await {
                Err(err) if !gone(&err) => {
                    return Err(format!("remove terminal {terminal}: {err}").into());
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Closes a session because the worktree that it worked in is deleted.
    pub async fn close_session_of_deleted_worktree(
        self: &Arc<Self>,
        id: &str,
        by: Actor,
    ) -> Result<(), PartError> {
        self.terminate_session(id, libc::SIGTERM).await;
        let closed = SessionClose {
            by: Some(by),
            reason: "worktree deleted".into(),
            ..SessionClose::default()
        };
        self.close_session(id, closed).await?;
        self.mark_session_closed(id);
        Ok(())
    }

    /// Ends the terminals of the session, and removes those that do not end.
    pub async fn terminate_session(self: &Arc<Self>, id: &str, signal: i32) {
        let Err(err) = self.terminate_session_checked(id, signal).await else {
            return;
        };
        self.logf(&format!(
            "session teardown failed for {id}: requested={} error={err}",
            signal_name(signal)
        ));
        if let Err(err) = self.intend_session_close(id).await {
            self.logf(&format!("session teardown intent failed for {id}: {err}"));
        }
        if let Some(monitor) = self.session_monitor(id) {
            monitor.stop_transcript_watchers();
        }
        for terminal in self.terminals.of(id) {
            let _ = self
                .remove_terminal_runtime(&CancelCtx::background(), &terminal)
                .await;
        }
    }

    async fn terminate_session_checked(
        self: &Arc<Self>,
        id: &str,
        signal: i32,
    ) -> Result<(), PartError> {
        if self.session_live(id).await {
            self.require_session_host(id).await?;
        }
        self.intend_session_close(id).await?;
        let terminals = self.terminals.of(id);
        let ended = self
            .terminate_session_runtime_checked(id, &terminals, signal)
            .await;
        if let Err(err) = ended {
            if let Some(monitor) = self.session_monitor(id) {
                monitor.clear_forced_stop();
            }
            self.store.clear_session_intentional_close(id).await;
            return Err(err);
        }
        self.end_run(id, RunEndReason::Killed, None, signal_name(signal))
            .await;
        Ok(())
    }

    async fn intend_session_close(&self, id: &str) -> Result<(), StoreError> {
        if let Some(monitor) = self.session_monitor(id) {
            monitor.mark_forced_stop();
        }
        let now = self.clock.wall();
        self.store.mark_session_intentional_close(id, now).await
    }

    /// Removes a session whose terminal is gone and that nothing could bring back.
    pub async fn remove_reaped_session(self: &Arc<Self>, id: &str) {
        let terminals = self.terminals.of(id);
        let placed_in = self.profile_placed_in(id).await;
        let session = self
            .store
            .across_profiles("load session being reaped")
            .session(id)
            .await;
        if let Some(session) = &session
            && let Err(err) = self.capture_session_snapshot(session).await
        {
            self.logf(&format!(
                "garden: preserving execution {id} before reaping: {err}"
            ));
        }
        self.kick_inbox(&Address::session(id));
        if let Some(monitor) = self.session_monitor(id) {
            monitor.stop_wake();
        }
        self.end_fork_offer(id).await;
        if let Some(monitor) = self.session_monitor(id) {
            monitor.fence_input().await;
        }
        let closed_asks = self.store.remove_session(id, ASK_CLOSED).await;
        if let Some(session) = &session {
            self.forget_session_pictures(session).await;
        }
        for terminal in &terminals {
            self.terminals.forget_title(terminal);
        }
        self.forget_monitor(id).await;
        self.mark_session_closed(id);
        self.announce_closed_asks(&closed_asks).await;
        self.release_crew_binding_if_session(id).await;
        self.close_session_surfaces(id).await;
        self.announce_unplacement(id, placed_in).await;
    }
}
