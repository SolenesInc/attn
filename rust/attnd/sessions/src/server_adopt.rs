use std::collections::hash_map::Entry;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::HandlerError;
use attn_garden::profiles::Placement;
use attn_harness::Error;
use attn_harness::harness::{Adoption, Receipt};
use attn_links::bridge::Route;
use attn_protocol::{
    AdoptServerConversationMessage, AdoptServerConversationResult, Session, SessionID,
};
use attn_rt::{CancelCtx, pausepoint};
use attn_store::{Kind, StoreError};
use uuid::Uuid;

use crate::prelude::*;
use crate::session_lifetime::is_chat;
use attnd_base::daemon::facts::{SESSION_REGISTERED, SESSION_REREGISTERED};
use attnd_base::daemon::route::BRIDGE_CALL;
use attnd_base::pausepoints::OUTPOST_ADOPTION_DEFERRED;
use attnd_base::sessions::harness_events::refused;
use attnd_base::sessions::session_profile::LaunchPlacement;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::sessions::server_adopt::PendingAdoptions;

const RETRY_LIMIT: Duration = Duration::from_secs(15);

pub fn register(f: &mut Features) {
    f.commands
        .machine(false, |d: Arc<Daemon>, ctx, m| async move {
            d.adopt_server_conversation_here(&ctx, m).await
        });
}

fn key(parent: &str, conversation: &str) -> (SessionID, String) {
    (parent.into(), conversation.into())
}

#[methods]
impl PendingAdoptions {
    fn record(&self, mut adoption: Adoption) {
        match self
            .0
            .lock()
            .entry(key(&adoption.parent, &adoption.conversation))
        {
            Entry::Occupied(mut held) => {
                adoption.reopen |= held.get().reopen;
                if adoption.title.is_empty() {
                    adoption.title.clone_from(&held.get().title);
                }
                held.insert(adoption);
            }
            Entry::Vacant(free) => {
                free.insert(adoption);
            }
        }
    }

    /// One that opens a closed session again stays, unless it is forced out.
    fn clear(&self, adoption: &Adoption, force: bool) {
        let key = key(&adoption.parent, &adoption.conversation);
        let mut held = self.0.lock();
        if held.get(&key).is_some_and(|held| force || !held.reopen) {
            held.remove(&key);
        }
    }

    fn all(&self) -> Vec<Adoption> {
        self.0.lock().values().cloned().collect()
    }
}

#[methods]
impl Daemon {
    /// Takes in a conversation that the harness's server started beside one of a session.
    pub async fn adopt_server_conversation(
        self: &Arc<Self>,
        adoption: Adoption,
    ) -> Option<Receipt> {
        if self.copied_session(&adoption.parent).await {
            let d = self.clone();
            return Some(Box::new(move |ctx| {
                Box::pin(async move { d.adopt_on_home(&ctx, adoption).await })
            }));
        }
        let adopted = self.commit_local_adoption(adoption).await;
        adopted.err().map(|err| refused(err.to_string().into()))
    }

    async fn adopt_server_conversation_here(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: AdoptServerConversationMessage,
    ) -> Result<AdoptServerConversationResult, Error> {
        let origin = self.origin_of(ctx);
        if let Some(origin) = &origin
            && self.session_host(&m.parent_session_id).await != origin.host
        {
            let (session, name) = (&m.parent_session_id, &origin.name);
            return Err(format!("session {session} does not run on {name}").into());
        }
        let adoption = Adoption {
            parent: m.parent_session_id,
            conversation: m.conversation,
            title: m.title.unwrap_or_default(),
            reopen: m.resume.unwrap_or_default(),
        };
        let session = self.commit_local_adoption(adoption).await?;
        let mut result = AdoptServerConversationResult::default();
        if session.is_empty() {
            return Ok(result);
        }
        if origin.is_some() {
            let copy = self.store.home().session_copy(&session).await?;
            result.copy = Some(copy);
        }
        result.session_id = Some(session);
        Ok(result)
    }

    async fn adopt_on_home(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        adoption: Adoption,
    ) -> Result<(), Error> {
        let pending = &self.sessions.pending_adoptions;
        let (conn, answer) = match self.home_conn().await {
            Ok(conn) => {
                let asked = AdoptServerConversationMessage {
                    parent_session_id: adoption.parent.clone(),
                    conversation: adoption.conversation.clone(),
                    title: Some(adoption.title.clone()),
                    resume: Some(adoption.reopen),
                    ..AdoptServerConversationMessage::new()
                };
                let route = Route::new();
                let answer = conn.call(ctx, BRIDGE_CALL, &asked, &route).await;
                let answer = answer.map_err(Error::from).and_then(|answer| {
                    Ok(serde_json::from_str::<AdoptServerConversationResult>(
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
                if answered
                    || self
                        .store
                        .across_profiles("check parent session before deferring outpost adoption")
                        .session(&adoption.parent)
                        .await
                        .is_none()
                {
                    pending.clear(&adoption, true);
                    return Err(err);
                }
                pending.record(adoption);
                pausepoint::at(OUTPOST_ADOPTION_DEFERRED).await;
                if let Some(current) = self.home_bridge()
                    && !conn.is_some_and(|conn| conn.is(&current))
                {
                    self.retry_pending_adoptions();
                }
                return Err(err);
            }
            (None, Ok(_)) => unreachable!(),
        };
        pending.clear(&adoption, answer.session_id.is_some() || adoption.reopen);
        let copy = answer.copy.unwrap_or_default();
        if copy.is_empty() {
            return Ok(());
        }
        self.apply_outpost_copy(conn.ctx(), &conn.peer().home_id, copy, "")
            .await
            .map_err(|err| format!("apply adopted session copy: {err}"))?;
        let Some(session) = answer.session_id.filter(|_| !adoption.title.is_empty()) else {
            return Ok(());
        };
        self.store
            .record_adopted_title(&session, &adoption.title)
            .await?;
        if let Some(monitor) = self.session_monitor(&session) {
            monitor.report_harness_title(&adoption.title).await;
        }
        Ok(())
    }

    /// Asks the home again, once it is reachable, for the adoptions that it has not answered.
    pub fn retry_pending_adoptions(self: &Arc<Self>) {
        let pending = self.sessions.pending_adoptions.all();
        if pending.is_empty() {
            return;
        }
        let d = self.clone();
        self.life.go("retryPendingAdoptions", async move {
            let (ctx, _limit) = d.life.ctx().with_timeout(RETRY_LIMIT);
            let store = d
                .store
                .across_profiles("check parent session before retrying outpost adoption");
            for adoption in pending {
                if store.session(&adoption.parent).await.is_none() {
                    d.sessions.pending_adoptions.clear(&adoption, true);
                    continue;
                }
                let conversation = adoption.conversation.clone();
                if let Err(err) = Box::pin(d.adopt_on_home(&ctx, adoption)).await {
                    d.logf(&format!(
                        "retry outpost worker adoption {conversation}: {err}"
                    ));
                }
            }
        });
    }

    async fn commit_local_adoption(
        self: &Arc<Self>,
        adoption: Adoption,
    ) -> Result<SessionID, StoreError> {
        let parent = adoption.parent;
        let d = self.clone();
        let committed = self.store.commit_adoption(attn_store::Adoption {
            id: Uuid::new_v4().to_string(),
            parent: parent.clone(),
            conversation: adoption.conversation,
            harness_title: adoption.title,
            reopen: adoption.reopen,
            can_reopen: Some(Box::new(move |id| {
                !d.session_teardown_in_flight(id) && !d.session_release_in_flight(id)
            })),
        });
        let outcome = committed.await?;
        let session = outcome.session;
        let hidden = !session.is_empty() && self.hidden(&session).await;
        if outcome.created || outcome.reopened {
            self.mark_session_live(&session);
            if hidden {
                self.mark_session_hidden(&session).await;
            }
            self.start_session_monitor(&session).await;
            #[expect(
                clippy::disallowed_methods,
                reason = "the app is told once the session is live"
            )]
            self.publish_fact(SESSION_REGISTERED, &session).await;
        } else if !hidden {
            return Ok(session);
        }
        let (d, shown) = (self.clone(), session.clone());
        self.life.go("showAdoptedWorker", async move {
            d.show_adopted_worker(&shown, &parent).await;
        });
        Ok(session)
    }

    async fn show_adopted_worker(self: &Arc<Self>, session: &str, parent: &str) {
        if !self.hidden(session).await {
            return;
        }
        if let Err(err) = self.show_worker_beside(session, parent).await {
            self.logf(&format!("show adopted worker {session}: {err}"));
        }
    }

    async fn show_worker_beside(
        self: &Arc<Self>,
        id: &str,
        parent: &str,
    ) -> Result<(), HandlerError> {
        let session = self
            .store
            .across_profiles("load adopted worker session to show")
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
        let id = SessionID::from(session);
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
    stored.map_or(Kind::Other, StoreError::kind)
}
