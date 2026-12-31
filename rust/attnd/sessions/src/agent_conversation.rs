//! Which conversation the agent in a terminal says it is in.

use std::sync::Arc;

use attn_git::checkout::Verdict;
use attn_harness::Error;
use attn_harness::harness::{ConversationRef, DirMissing, Kind, Lifetime, Move, Receipt};
use attn_protocol::Session;
use attn_rt::bus::Event;
use attn_rt::golang::quote;
use attn_rt::{CancelCtx, pausepoint};
use attn_session_monitor::{
    Conversation, ConversationObservation, ConversationProposal, ConversationReceipt, Monitor,
};
use serde_json::Map;

use crate::prelude::*;
use attnd_base::daemon::facts::SESSION_CONVERSATION_CHANGED;
use attnd_base::pausepoints;
use attnd_base::sessions::agent_conversation::{ConversationTransition, observed};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const AGENT_SHELL: &str = "shell";

type Proposed = (Option<Arc<ConversationReceipt>>, bool);

fn waits(receipt: Arc<ConversationReceipt>) -> Receipt {
    Box::new(move |ctx| Box::pin(async move { receipt.wait(&ctx).await }))
}

#[methods]
impl Daemon {
    /// None when nobody has to wait for the move.
    pub async fn conversation_moved(
        self: &Arc<Self>,
        terminal: &str,
        moved: Move,
    ) -> Result<Option<Receipt>, Error> {
        if moved.server_confirmed {
            self.conversation_in(terminal, moved).await;
            return Ok(None);
        }
        let receipt = self.propose_move(terminal, moved).await?;
        Ok(receipt.filter(|receipt| receipt.must_wait()).map(waits))
    }

    async fn propose_move(
        self: &Arc<Self>,
        terminal: &str,
        moved: Move,
    ) -> Result<Option<Arc<ConversationReceipt>>, Error> {
        let mut terminal = terminal.to_string();
        let native = moved.conversation.clone();
        if let Some(caller) = self.resolve_caller(&terminal).await {
            if caller.view.is_empty() {
                self.logf(&format!(
                    "agent conversation: no terminal shows the conversation of {terminal}"
                ));
                return Ok(None);
            }
            terminal = caller.view.into_inner();
        }
        let session = self.session_in_terminal(&terminal).await;
        if moved.path.is_empty() && !self.server_owns(&session).await {
            self.logf(&format!(
                "agent conversation: ignored pathless observation terminal={terminal} native={native}"
            ));
            return Ok(None);
        }
        let store = self
            .store
            .across_profiles("admit observed conversation for terminal session");
        if let Some(row) = store.session(&session).await {
            self.admit_conversation(&row, &native).await?;
        }
        let held = store.session_conversation(&session).await.native_id;
        if !held.is_empty() && held != native {
            pausepoint::at(pausepoints::CONVERSATION_OBSERVED).await;
        }
        match self.conversation_in(&terminal, moved).await {
            (receipt, true) => Ok(receipt),
            (_, false) => Err("conversation observation could not be saved".into()),
        }
    }

    async fn conversation_in(self: &Arc<Self>, terminal: &str, moved: Move) -> Proposed {
        let session = self.session_in_terminal(terminal).await;
        let (observation, mut run) = observed(moved);
        if run.is_empty() && !terminal.is_empty() {
            run = self.backend.runtime_lifecycle(terminal).unwrap_or_default();
        }
        let Some(monitor) = self.monitor_in_terminal(terminal, &session).await else {
            return (None, false);
        };
        let proposal = ConversationProposal::Observed;
        monitor
            .propose_conversation(observation, proposal, terminal, &run)
            .await
    }

    /// Takes in what an agent's terminal says it is in: the session goes on in it, or the terminal moves on to the
    /// session that has it or to a new one.
    pub async fn accept_monitor_conversation(
        self: &Arc<Self>,
        source: Option<&Arc<Monitor>>,
        proposed: &Conversation,
    ) -> bool {
        let (terminal, observed) = (proposed.terminal.as_str(), &proposed.observation);
        let native = &*observed.native_id;
        let placed = self.terminals.showing(terminal);
        let current = placed.unwrap_or_default();
        if !self.conversation_is_session(&current).await {
            let session = self.session_in_terminal(terminal).await;
            let _lifecycle = self.lock_session_lifecycles([&*session]).await;
            return still_pending(source, proposed)
                && self.observe_or_queue_conversation(&session, observed).await;
        }
        let store = self
            .store
            .across_profiles("apply monitor conversation for terminal session");
        let held = store.session_conversation(&current).await.native_id;
        let mut owner = attn_protocol::SessionID::default();
        if held != native {
            owner = self.store.conversation_owner(&current, native).await;
            if !held.is_empty() {
                pausepoint::at(pausepoints::CONVERSATION_OWNER_RESOLVED).await;
            }
        }
        let _lifecycles = self
            .lock_session_lifecycles([&*current, owner.as_str()])
            .await;
        let ends = self.lock_terminal_ends(&current).await;
        if !still_pending(source, proposed) {
            return false;
        }
        let session = store.session(&current).await;
        let still_shown = self.terminals.showing(terminal).unwrap_or_default() == current;
        let Some(session) = session.filter(|_| still_shown) else {
            return self.dropped_from(terminal, &current, native);
        };
        if !self.terminal_live(terminal).await {
            return self.dropped_from(terminal, &current, native);
        }
        if let Err(err) = self.admit_conversation(&session, native).await {
            self.logf(&format!(
                "agent conversation refused: terminal={terminal}: {err}"
            ));
            return false;
        }
        if self.run_replaced(session.id.as_str(), &proposed.run) {
            let run = &proposed.run;
            self.logf(&format!("agent conversation: dropped {native} from terminal {terminal}, reported by run {run} that a reload replaced"));
            return false;
        }
        let moved = ConversationTransition::Move;
        let held = store
            .session_conversation(session.id.as_str())
            .await
            .native_id;
        if held == native {
            return self
                .apply_agent_conversation(session.id.as_str(), observed, moved)
                .await;
        }
        let now = self
            .store
            .conversation_owner(session.id.as_str(), native)
            .await;
        if now != owner {
            let (owner, now) = (quote(owner.as_str()), quote(now.as_str()));
            self.logf(&format!("agent conversation: dropped {native} from terminal {terminal}; its owner changed from {owner} to {now} meanwhile"));
            return false;
        }
        let goes_on = match owner.is_empty() {
            true => held.is_empty(),
            false => {
                self.session_live(owner.as_str()).await
                    && !self
                        .conversation_shows_in_many_terminals(session.id.as_str())
                        .await
            }
        };
        if goes_on {
            return self
                .apply_agent_conversation(session.id.as_str(), observed, moved)
                .await;
        }
        let succeeded = match owner.is_empty() {
            true => self.opened(&ends, terminal, &session, observed).await,
            false => {
                self.shows(&ends, terminal, &session, owner.as_str(), observed)
                    .await
            }
        };
        if let Err(err) = &succeeded {
            self.logf(&format!("agent conversation: terminal {terminal} could not move on from session {} for {native}; it keeps it: {err}", session.id));
        }
        succeeded.is_ok()
    }

    fn dropped_from(&self, terminal: &str, session: &str, native: &str) -> bool {
        self.logf(&format!("agent conversation: dropped {native} from terminal {terminal}, which no longer runs session {session}"));
        false
    }

    /// Whether each conversation of the terminal's harness is a session of its own.
    async fn conversation_is_session(&self, id: &str) -> bool {
        if id.is_empty() {
            return false;
        }
        let Some(session) = self
            .store
            .across_profiles("check harness conversation_is_session for session")
            .session(id)
            .await
        else {
            return true;
        };
        let kind = Kind::from_wire(&session.kind).unwrap_or(Kind::Terminal);
        self.lifetime(id).await == Lifetime::InServer
            || self
                .facts_or_none(&session.agent, kind)
                .conversation_is_session
    }

    /// The caller holds the session's lease. Go looks for the session under the monitor's lock. Here it is looked for
    /// again after the queueing, so that a launch that stores the session in between leaves nothing queued.
    async fn observe_or_queue_conversation(
        self: &Arc<Self>,
        session: &str,
        observed: &ConversationObservation,
    ) -> bool {
        let Some(monitor) = self.session_monitor(session) else {
            return false;
        };
        let mut observed = observed.clone();
        let store = self
            .store
            .across_profiles("check whether session exists before queueing conversation");
        if store.session(session).await.is_none() {
            monitor.queue_conversation_while(|| true, observed);
            if store.session(session).await.is_none() {
                return true;
            }
            match monitor.take_queued_conversation() {
                Some(queued) => observed = queued,
                None => return true,
            }
        }
        self.apply_agent_conversation(session, &observed, ConversationTransition::Move)
            .await
    }

    pub async fn apply_agent_conversation(
        self: &Arc<Self>,
        session: &str,
        observed: &ConversationObservation,
        transition: ConversationTransition,
    ) -> bool {
        let (native, path) = (
            &*observed.native_id,
            observed.transcript_path.as_unverified_str(),
        );
        let mut payload = Map::new();
        if !path.is_empty() {
            payload.insert("transcript_path".into(), path.into());
        }
        let facts = vec![Event::with_payload(
            SESSION_CONVERSATION_CHANGED,
            session,
            &payload,
        )];
        let store = &self.store;
        let changed = match transition {
            ConversationTransition::Move => {
                store
                    .transition_session_conversation(session, native, path, facts)
                    .await
            }
            ConversationTransition::Claim => {
                store
                    .claim_session_conversation(session, native, path, facts)
                    .await
            }
            ConversationTransition::ResumeID => {
                store
                    .transition_session_resume_id(session, native, facts)
                    .await
            }
        };
        match changed {
            Ok(true) => {}
            Ok(false) => return true,
            Err(err) if err.is(attn_store::Kind::ConversationClaimed) => {
                self.logf(&format!(
                    "agent conversation: {native} is bound to another session, session={session}"
                ));
                return false;
            }
            Err(err) => {
                self.logf(&format!(
                    "agent conversation: transition failed session={session} native={native}: {err}"
                ));
                return false;
            }
        }
        self.reset_session_activity(session);
        self.announce_committed().await;
        self.mirror_label(session).await;
        true
    }

    pub async fn can_revive_session(self: &Arc<Self>, session: &Session) -> bool {
        !self
            .store
            .session_close_intentional(session.id.as_str())
            .await
            && self
                .store
                .launch_intent(session.id.as_str())
                .await
                .is_some()
            && self.session_conversation_survives(session).await
    }

    /// Whether starting the session again picks up what it held. An agent whose first prompt never came holds nothing.
    async fn session_conversation_survives(self: &Arc<Self>, session: &Session) -> bool {
        let id = session.id.as_str();
        let served = self.server_owns(id).await && !self.server_conversation(id).await.is_empty();
        if served || session.agent == AGENT_SHELL {
            return true;
        }
        let resumed = self.resume_target(&session.agent, id, "").await;
        let place = self.session_place(id).await;
        let host = place.outpost();
        if !host.is_empty() {
            let kind = self.kind_of(id).await;
            let (agent, profile) = (&session.agent, &session.profile_id);
            let looked = self
                .placed_conversation_readiness(
                    id,
                    host,
                    agent,
                    kind,
                    profile.as_str(),
                    &resumed,
                    false,
                )
                .await;
            match looked {
                Ok(found) if found.known => return true,
                Ok(_) => {}
                Err(err) => {
                    self.logf(&format!("recovery: keeping session {id} after conversation lookup on {host} failed: {err}"));
                    return true;
                }
            }
        } else if place.known() && self.is_here(place.id()) && !resumed.is_empty() {
            if !self.knows_harness(&session.agent) {
                return true;
            }
            let (dir, dir_missing) = match self.local_directory(session).await {
                Some(dir) => {
                    let directory = Verdict::local(&dir).await;
                    (
                        dir.into_string(),
                        DirMissing::from_verdict_or_error(&directory),
                    )
                }
                None => (String::new(), DirMissing::Present),
            };
            let conversation = ConversationRef {
                harness: session.agent.clone(),
                session: session.id.clone(),
                id: resumed,
                dir_missing,
                dir,
                ..ConversationRef::default()
            };
            let ctx = CancelCtx::background();
            let conversations = self.conversations_of(&conversation).await;
            let checked = conversations
                .check(&ctx, std::slice::from_ref(&conversation))
                .await;
            let found = checked.get(&conversation);
            if found.is_some_and(|found| found.resumable || found.check_failed) {
                return true;
            }
        }
        !self.store.agent_driver_run(id).await.run_id.is_empty()
            || !self.store.agent_metadata(id).await.trim().is_empty()
    }
}

fn still_pending(source: Option<&Arc<Monitor>>, proposed: &Conversation) -> bool {
    let Some(source) = source else { return true };
    source.still_proposes(proposed)
}
