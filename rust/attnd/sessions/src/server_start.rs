use std::collections::hash_map::Entry;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::HandlerError;
use attn_garden::profiles::Placement;
use attn_harness::Error;
use attn_harness::harness::{Receipt, StartedConversation};
use attn_links::bridge::Route;
use attn_protocol::{
    Session, SessionID, StartServerConversationMessage, StartServerConversationResult,
};
use attn_rt::{CancelCtx, pausepoint};
use attn_session_monitor::RunRecord;
use attn_store::{Kind, StoreError};
use uuid::Uuid;

use crate::prelude::*;
use crate::session_lifetime::is_chat;
use attnd_base::daemon::facts::{SESSION_REGISTERED, SESSION_REREGISTERED};
use attnd_base::daemon::route::BRIDGE_CALL;
use attnd_base::pausepoints::OUTPOST_START_DEFERRED;
use attnd_base::sessions::harness_events::refused;
use attnd_base::sessions::session_profile::LaunchPlacement;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::sessions::server_start::PendingStarts;

const RETRY_LIMIT: Duration = Duration::from_secs(15);

pub fn register(f: &mut Features) {
    f.commands
        .machine(false, |d: Arc<Daemon>, ctx, m| async move {
            d.start_server_conversation_here(&ctx, m).await
        });
}

fn key(parent: &SessionID, conversation: &str) -> (SessionID, String) {
    (parent.clone(), conversation.into())
}

#[methods]
impl PendingStarts {
    fn record(&self, mut started: StartedConversation) {
        match self
            .0
            .lock()
            .entry(key(&started.parent, &started.conversation))
        {
            Entry::Occupied(mut held) => {
                started.reopen |= held.get().reopen;
                if started.title.is_empty() {
                    started.title.clone_from(&held.get().title);
                }
                held.insert(started);
            }
            Entry::Vacant(free) => {
                free.insert(started);
            }
        }
    }

    /// One that opens a closed session again stays, unless it is forced out.
    fn clear(&self, started: &StartedConversation, force: bool) {
        let key = key(&started.parent, &started.conversation);
        let mut held = self.0.lock();
        if held.get(&key).is_some_and(|held| force || !held.reopen) {
            held.remove(&key);
        }
    }

    fn all(&self) -> Vec<StartedConversation> {
        self.0.lock().values().cloned().collect()
    }
}

#[methods]
impl Daemon {
    async fn start_runs_on_home(&self, parent: &str) -> bool {
        if self.copied_session(parent).await {
            return true;
        }
        if let Some(anchor) = self.store.started_live_anchor(parent).await {
            return self.copied_session(anchor.as_str()).await;
        }
        self.enrollment_status().is_outpost() && self.store.session_host(parent).await.is_none()
    }

    async fn start_parent_still_live(&self, parent: &str) -> bool {
        if self.store.started_live_anchor(parent).await.is_some() {
            return true;
        }
        self.enrollment_status().is_outpost()
            && (self.copied_session(parent).await
                || self.store.session_host(parent).await.is_none())
    }

    /// Gives a session of its own to a conversation that a harness's server started beside another session.
    pub async fn start_server_conversation(
        self: &Arc<Self>,
        started: StartedConversation,
    ) -> Option<Receipt> {
        if self.start_runs_on_home(started.parent.as_str()).await {
            let d = self.clone();
            return Some(Box::new(move |ctx| {
                Box::pin(async move { d.start_on_home(&ctx, started).await })
            }));
        }
        let outcome = self.commit_local_start(started).await;
        outcome.err().map(|err| refused(err.to_string().into()))
    }

    async fn start_server_conversation_here(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: StartServerConversationMessage,
    ) -> Result<StartServerConversationResult, Error> {
        let origin = self.origin_of(ctx);
        if let Some(origin) = &origin {
            let anchor = self
                .store
                .started_live_anchor(m.parent_session_id.as_str())
                .await
                .unwrap_or_else(|| m.parent_session_id.clone());
            if self.session_host(anchor.as_str()).await != origin.host {
                let (session, name) = (&m.parent_session_id, &origin.name);
                return Err(format!("session {session} does not run on {name}").into());
            }
        }
        let started = StartedConversation {
            parent: m.parent_session_id,
            conversation: m.conversation,
            title: m.title.unwrap_or_default(),
            reopen: m.resume.unwrap_or_default(),
        };
        let session = self.commit_local_start(started).await?;
        let mut result = StartServerConversationResult::default();
        if session.is_empty() {
            return Ok(result);
        }
        if origin.is_some() {
            let copy = self.store.home().session_copy(session.as_str()).await?;
            result.copy = Some(copy);
        }
        result.session_id = Some(session);
        Ok(result)
    }

    async fn start_on_home(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        started: StartedConversation,
    ) -> Result<(), Error> {
        let pending = &self.sessions.pending_starts;
        let (conn, answer) = match self.home_conn().await {
            Ok(conn) => {
                let asked = StartServerConversationMessage {
                    parent_session_id: started.parent.clone(),
                    conversation: started.conversation.clone(),
                    title: Some(started.title.clone()),
                    resume: Some(started.reopen),
                    ..StartServerConversationMessage::new()
                };
                let route = Route::new();
                let answer = conn.call(ctx, BRIDGE_CALL, &asked, &route).await;
                let answer = answer.map_err(Error::from).and_then(|answer| {
                    Ok(serde_json::from_str::<StartServerConversationResult>(
                        answer.text(),
                    )?)
                });
                (Some(conn), answer)
            }
            Err(err) => (None, Err(err)),
        };
        let (conn, answer) = match (conn, answer) {
            (Some(conn), Ok(answer)) => (conn, answer),
            (conn, Err(err)) => {
                let answered = self.enrollment_status().is_home() || self.bridge_answered(&err);
                if answered || !self.start_parent_still_live(started.parent.as_str()).await {
                    pending.clear(&started, true);
                    return Err(err);
                }
                pending.record(started);
                pausepoint::at(OUTPOST_START_DEFERRED).await;
                if let Some(current) = self.home_bridge()
                    && !conn.is_some_and(|conn| conn.is(&current))
                {
                    self.retry_pending_starts();
                }
                return Err(err);
            }
            (None, Ok(_)) => unreachable!(),
        };
        pending.clear(&started, answer.session_id.is_some() || started.reopen);
        let copy = answer.copy.unwrap_or_default();
        if copy.is_empty() {
            return Ok(());
        }
        self.apply_outpost_copy(conn.ctx(), &conn.peer().home_id, copy, "")
            .await
            .map_err(|err| format!("apply started session copy: {err}"))?;
        let Some(session) = answer.session_id else {
            return Ok(());
        };
        self.begin_started_chat(session.as_str()).await;
        if started.title.is_empty() {
            return Ok(());
        }
        self.store
            .record_started_title(&session, &started.title)
            .await?;
        if let Some(monitor) = self.session_monitor(session.as_str()) {
            monitor.report_harness_title(&started.title).await;
        }
        Ok(())
    }

    /// Gives a chat that no launch began the run that attn takes its states for. A chat's run has the id of its session.
    async fn begin_started_chat(&self, session: &str) {
        let doing = "check whether a started session is a chat";
        let row = self.store.across_profiles(doing).session(session).await;
        let runs_here = self.session_place(session).await.outpost().is_empty();
        if let Some(monitor) = self.session_monitor(session)
            && runs_here
            && row.as_ref().is_some_and(is_chat)
        {
            let run = RunRecord {
                id: session.into(),
                ..RunRecord::default()
            };
            monitor.restore_run(run).await;
        }
    }

    /// Asks the home again, once it is reachable, for the started conversations that it has not answered.
    pub fn retry_pending_starts(self: &Arc<Self>) {
        let pending = self.sessions.pending_starts.all();
        if pending.is_empty() {
            return;
        }
        let d = self.clone();
        self.life.go("retryPendingStarts", async move {
            let (ctx, _limit) = d.life.ctx().with_timeout(RETRY_LIMIT);
            for started in pending {
                if !d.start_parent_still_live(started.parent.as_str()).await {
                    d.sessions.pending_starts.clear(&started, true);
                    continue;
                }
                let conversation = started.conversation.clone();
                if let Err(err) = Box::pin(d.start_on_home(&ctx, started)).await {
                    d.logf(&format!(
                        "retry outpost started conversation {conversation}: {err}"
                    ));
                }
            }
        });
    }

    async fn commit_local_start(
        self: &Arc<Self>,
        started: StartedConversation,
    ) -> Result<SessionID, StoreError> {
        let parent = started.parent;
        let d = self.clone();
        let committed = self
            .store
            .commit_started_conversation(attn_store::StartedConversation {
                id: SessionID::new(Uuid::new_v4().to_string()),
                parent: parent.clone(),
                conversation: started.conversation,
                harness_title: started.title,
                reopen: started.reopen,
                can_reopen: Some(Box::new(move |id| {
                    !d.session_teardown_in_flight(id) && !d.session_release_in_flight(id)
                })),
            });
        let outcome = committed.await?;
        let session = outcome.session;
        let hidden = !session.is_empty() && self.hidden(session.as_str()).await;
        if outcome.created || outcome.reopened {
            self.mark_session_live(session.as_str());
            if hidden {
                self.mark_session_hidden(session.as_str()).await;
            }
            self.start_session_monitor(session.as_str()).await;
            self.begin_started_chat(session.as_str()).await;
            #[expect(
                clippy::disallowed_methods,
                reason = "the app is told once the session is live"
            )]
            self.publish_fact(SESSION_REGISTERED, session.as_str())
                .await;
        } else if !hidden {
            return Ok(session);
        }
        let show = !self
            .store
            .across_profiles("check whether started session is a chat before placing a tile")
            .session(session.as_str())
            .await
            .as_ref()
            .is_some_and(is_chat);
        if show {
            let (d, shown) = (self.clone(), session.clone());
            self.life.go("showStartedWorker", async move {
                d.show_started_worker(shown.as_str(), parent.as_str()).await;
            });
        }
        Ok(session)
    }

    async fn show_started_worker(self: &Arc<Self>, session: &str, parent: &str) {
        if !self.hidden(session).await {
            return;
        }
        if let Err(err) = self.show_worker_beside(session, parent).await {
            self.logf(&format!("show started worker {session}: {err}"));
        }
    }

    async fn show_worker_beside(
        self: &Arc<Self>,
        id: &str,
        parent: &str,
    ) -> Result<(), HandlerError> {
        let session = self
            .store
            .across_profiles("load started worker session to show")
            .session(id)
            .await;
        if session.as_ref().is_some_and(is_chat) {
            let beside = self.placement_beside(parent).await;
            return self
                .show_chat(id, beside.map(LaunchPlacement::beside))
                .await;
        }
        let (spawn, mut policy) = self.spawn_showing(id, 80, 24).await?;
        if let Some(beside) = self.placement_beside(parent).await {
            policy.launch_placement = Some(LaunchPlacement::beside(beside));
        }
        policy.user_started = false;
        policy.only_if_hidden = true;
        self.run_spawn_pipeline(spawn, policy, None).await?;
        Ok(())
    }

    /// Starts what shows the session's conversation again, focused, and beside the placement when there is one. Only a
    /// session that `hidden` names needs it.
    pub async fn show_hidden(
        self: &Arc<Self>,
        session: &str,
        beside: Option<Placement>,
    ) -> Result<(), StoreError> {
        let shown = self.start_showing(session, beside).await;
        shown.map_err(|err| StoreError::of(kind_behind(&*err), err.to_string()))
    }

    async fn start_showing(
        self: &Arc<Self>,
        session: &str,
        beside: Option<Placement>,
    ) -> Result<(), HandlerError> {
        let id = SessionID::new(session);
        let beside = beside.map(LaunchPlacement::focused_beside);
        let known: Option<Session> = self
            .store
            .across_profiles("load hidden session to show")
            .session(session)
            .await;
        if known.as_ref().is_some_and(is_chat) {
            return self
                .resume_as_member(&id, self.show_chat(session, beside))
                .await;
        }
        let (spawn, mut policy) = self.spawn_showing(session, 80, 24).await?;
        if beside.is_some() {
            policy.launch_placement = beside;
        }
        policy.only_if_hidden = true;
        let showing = async {
            let shown = self.run_spawn_pipeline(spawn, policy, None).await;
            match shown {
                Ok(_) => Ok(()),
                Err(err) => Err(attnd_base::crew::failed(
                    &format!("show session {session}"),
                    err,
                )),
            }
        };
        self.resume_as_member(&id, Box::pin(showing)).await
    }

    async fn show_chat(
        self: &Arc<Self>,
        id: &str,
        beside: Option<LaunchPlacement>,
    ) -> Result<(), HandlerError> {
        let _lease = self.lock_session_lifecycle(id).await;
        let Some(session) = self
            .store
            .across_profiles("load hidden chat session to place")
            .session(id)
            .await
        else {
            return Ok(());
        };
        if !self.hidden(id).await {
            return Ok(());
        }
        let place = beside.unwrap_or_else(LaunchPlacement::vertical);
        self.place_announcing(&session, Some(&place), None, Some(SESSION_REREGISTERED))
            .await?;
        self.mark_session_live(id);
        Ok(())
    }
}

/// What a caller asks of the error, also when it wraps the store's own.
pub(super) fn kind_behind(err: &(dyn std::error::Error + 'static)) -> Kind {
    let mut chain = std::iter::successors(Some(err), |err| err.source());
    let stored = chain.find_map(|err| err.downcast_ref::<StoreError>());
    stored.map_or(Kind::Other, |err| err.kind().clone())
}
