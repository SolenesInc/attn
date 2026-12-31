//! A terminal moves on from one session to another when its agent changes conversation.

use std::sync::Arc;

use attn_foundation::crashpoint;
use attn_harness::harness::{Kind, Lifetime, TerminalEvent};
use attn_protocol::Session;
use attn_protocol::go_values::CREW_KEY_REF_PREFIX;
use attn_rt::bus::Event;
use attn_rt::pausepoint;
use attn_session_monitor::ConversationObservation;
use attn_store::{
    SessionClose, SessionClosure, SessionConversation, StoreError, Succession, SuccessionFacts,
};

use crate::prelude::*;
use attnd_api::terminals::terminal_end::TerminalEnds;
use attnd_base::crew::members::CrewAsker;
use attnd_base::daemon::facts::{
    ASK_CLOSED, CREW_BOUND, CREW_UPDATED, PROFILE_ARRANGEMENT_CHANGED, SESSION_REGISTERED,
    SESSION_REREGISTERED,
};
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const CRASH_AFTER_COMMIT: &str = "succession-committed";

fn moved_on(because: &str, to: &str) -> SessionClose {
    SessionClose {
        reason: format!("{because}; its terminal moved on to {to}"),
        ..SessionClose::default()
    }
}

#[methods]
impl Daemon {
    /// The agent began a conversation that no session has, and a new session opens for it.
    pub async fn opened(
        self: &Arc<Self>,
        ends: &TerminalEnds,
        terminal: &str,
        from: &Session,
        observed: &ConversationObservation,
    ) -> Result<(), StoreError> {
        let to = attn_protocol::SessionID::new(uuid::Uuid::new_v4().to_string());
        let mut succession = Succession {
            close: moved_on("cleared", to.as_str()),
            to,
            ..Succession::default()
        };
        if self.lifetime(from.id.as_str()).await == Lifetime::InServer {
            let tools = self
                .carries_agent_tools(
                    &from.agent,
                    Kind::from_wire(&from.kind).unwrap_or(Kind::Terminal),
                )
                .await;
            succession.agent_tools = Some(tools);
        }
        if let Some(member) = self.crew_member_for_session(from.id.as_str()).await
            && !ends.others_run(&[terminal]).await
        {
            (succession.member, succession.label) = (member.id, member.name);
        }
        let fork_of = observed.forked.then_some(from.id.as_str());
        self.succeed(ends, terminal, from, succession, observed, fork_of)
            .await
    }

    /// The agent resumed a conversation of another session, which takes the terminal over.
    pub async fn shows(
        self: &Arc<Self>,
        ends: &TerminalEnds,
        terminal: &str,
        from: &Session,
        owner: &str,
        observed: &ConversationObservation,
    ) -> Result<(), StoreError> {
        let open = self
            .store
            .for_profile(from.profile_id.as_str())
            .session(owner)
            .await
            .is_some();
        let succession = Succession {
            to: attn_protocol::SessionID::new(owner),
            close: moved_on("resumed", owner),
            keep_to: open && self.lifetime(owner).await == Lifetime::InServer,
            ..Succession::default()
        };
        self.succeed(ends, terminal, from, succession, observed, None)
            .await
    }

    async fn succeed(
        self: &Arc<Self>,
        ends: &TerminalEnds,
        terminal: &str,
        from: &Session,
        mut succession: Succession,
        observed: &ConversationObservation,
        fork_of: Option<&str>,
    ) -> Result<(), StoreError> {
        let live = self.live_terminals().await;
        succession.keep_from =
            ends.others_run(&[terminal]).await || self.keeps_when_left(from.id.as_str()).await;
        succession.live = live;
        if !succession.keep_from
            && let Err(err) = self.capture_session_snapshot(from).await
        {
            let id = &from.id;
            self.logf(&format!("garden: preserving execution {id}: {err}"));
        }
        succession.from.clone_from(&from.id);
        succession.conversation = SessionConversation {
            native_id: observed.native_id.clone(),
            transcript_path: observed.transcript_path.clone(),
        };
        let (to, member) = (succession.to.clone(), succession.member.clone());
        let keep_from = succession.keep_from;
        let facts = SuccessionFacts {
            member_updated: CREW_UPDATED.into(),
            member_bound: CREW_BOUND.into(),
            registered: SESSION_REGISTERED.into(),
            ask_closed: ASK_CLOSED.into(),
            arranged: Some(Event::new(
                PROFILE_ARRANGEMENT_CHANGED,
                from.profile_id.as_str(),
            )),
        };
        let outcome = {
            let _roles = match member.is_empty() {
                true => None,
                false => Some(self.lock_garden_roles().await),
            };
            let committed = self.store.commit_succession(succession, terminal, facts);
            committed.await?
        };
        crashpoint::at(CRASH_AFTER_COMMIT).await;
        if let Some(original) = fork_of {
            self.sessions.fork_offers.offer(to.as_str(), original);
        }
        if outcome.member_day.changed {
            self.invalidate_garden_seed_parties("crew handoff").await;
            self.logf(&format!(
                "crew: {member}'s binding moved from session {} to {to}",
                from.id
            ));
            let d = self.clone();
            self.life.go("crew-retired-clear", async move {
                d.ask_retired_member_to_close(&member).await;
            });
        }
        self.announce_committed().await;
        let handed = TerminalEvent::Handed {
            profile: from.profile_id.to_string(),
        };
        self.terminal_event(terminal, handed).await;
        self.mirror_label(to.as_str()).await;

        self.mark_session_live(to.as_str());
        if keep_from {
            if self.hidden(from.id.as_str()).await {
                self.forget_program_status(from.id.as_str()).await;
                self.mark_session_hidden(from.id.as_str()).await;
            }
            #[expect(
                clippy::disallowed_methods,
                reason = "the app is told once the session that takes over is live"
            )]
            self.publish_fact(SESSION_REREGISTERED, from.id.as_str())
                .await;
        } else {
            let closed = SessionClosure {
                asks: outcome.closed_asks,
                ..SessionClosure::default()
            };
            let closed = std::future::ready(Ok(Some(closed)));
            if let Err(err) = self
                .record_session_close(from.id.as_str(), Some(from), closed)
                .await
            {
                self.logf(&format!("record succession close of {}: {err}", from.id));
            }
            self.mark_session_closed(from.id.as_str());
        }
        self.logf(&format!(
            "terminal {terminal} moved on from session {} to {to} for conversation {}",
            from.id, observed.native_id
        ));
        Ok(())
    }

    async fn ask_retired_member_to_close(self: &Arc<Self>, key: &str) {
        let Ok(member) = self.crew_member(key).await else {
            return;
        };
        if !member.retired {
            return;
        }
        pausepoint::at(pausepoints::MEMBER_RETIRED_CLEAR_CLOSE).await;
        let asked = format!("{CREW_KEY_REF_PREFIX}{key}");
        let asker = CrewAsker {
            profile: attn_protocol::ProfileRef::new(&member.profile_id),
            ..CrewAsker::default()
        };
        if let Err(err) = self.crew_close(&asker, &asked).await {
            self.logf(&format!(
                "crew: asking retired member {} to close after its clear: {err}",
                member.name
            ));
        }
    }

    /// Whether the conversation goes on in its harness's server when its terminal shows another.
    async fn keeps_when_left(&self, session: &str) -> bool {
        !self.server_conversation(session).await.is_empty()
    }

    async fn forget_program_status(&self, session: &str) {
        let Some(monitor) = self.session_monitor(session) else {
            return;
        };
        let forget = |e: &mut attn_session_monitor::Evidence| {
            e.terminal.heartbeat = None;
            e.clear_program_status();
        };
        monitor.update_evidence(|_| false, forget).await;
    }
}
