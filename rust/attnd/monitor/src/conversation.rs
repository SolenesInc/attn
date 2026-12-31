use std::sync::Arc;

use attn_harness::harness::{TerminalEvent, parse_server_caller};
use attn_protocol::SessionID;
use attn_rt::pausepoint;
use attn_session_monitor::{
    Conversation, ConversationOutcome, ConversationOutcomeKind, ConversationProposal, Monitor,
};

use crate::prelude::*;
use attnd_base::pausepoints;
use attnd_base::sessions::agent_conversation::ConversationTransition;
use attnd_base::sessions::recovered_evidence::LiveTerminal;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub(crate) async fn resolve_monitor_conversation(
        self: &Arc<Self>,
        session: &str,
        proposed: &Conversation,
        source: Option<&Arc<Monitor>>,
    ) -> ConversationOutcome {
        let (terminal, observed) = (proposed.terminal.as_str(), &proposed.observation);
        let native = &observed.native_id;
        if native.is_empty() {
            return ConversationOutcome::default();
        }
        let shown = || match terminal {
            "" => session.to_string(),
            terminal => self.terminals.showing(terminal).unwrap_or_default(),
        };
        let mut outcome = ConversationOutcome {
            conversation: native.clone(),
            kind: Some(ConversationOutcomeKind::Dropped),
            session: SessionID::default(),
            reason: "conversation move was refused".into(),
        };
        let store = self
            .store
            .across_profiles("resolves a session monitor's conversation binding by session id");
        let before = shown();
        let held = store.session_conversation(&before).await.native_id;
        let _lifecycle;
        let accepted = if terminal.is_empty() {
            _lifecycle = self.lock_session_lifecycles([session]).await;
            if source.is_some_and(|source| !source.still_proposes(proposed))
                || store.session(session).await.is_none()
            {
                return outcome;
            }
            let transition = match proposed.proposal {
                _ if observed.transcript_path.is_empty() => ConversationTransition::ResumeID,
                ConversationProposal::Reported => ConversationTransition::Claim,
                ConversationProposal::Observed => ConversationTransition::Move,
            };
            self.apply_agent_conversation(session, observed, transition)
                .await
        } else {
            self.accept_monitor_conversation(source, proposed).await
        };
        let after = shown();
        outcome.session = SessionID::new(&after);
        if !accepted && store.session_conversation(&after).await.native_id != *native {
            return outcome;
        }
        outcome.reason = String::new();
        outcome.kind = Some(match &held {
            held if held.is_empty() || held == native => ConversationOutcomeKind::Bound,
            _ => ConversationOutcomeKind::InPlace,
        });
        if after != before {
            let current = store.session(&after).await;
            let succeeds = current.and_then(|current| current.succeeds);
            outcome.kind = Some(
                match succeeds.as_ref().map_or("", SessionID::as_str) == session {
                    true => ConversationOutcomeKind::Opened,
                    false => ConversationOutcomeKind::Shows,
                },
            );
        }
        outcome
    }

    pub(crate) async fn conversation_applied(
        self: &Arc<Self>,
        source: &Arc<Monitor>,
        outcome: ConversationOutcome,
    ) {
        let native = &outcome.conversation;
        let Some(candidate) = source.candidate(native) else {
            return;
        };
        if outcome.kind == Some(ConversationOutcomeKind::Dropped) {
            source.adopt_dropped(&candidate);
            source
                .settle_conversation(native, source, &outcome.reason)
                .await;
            pausepoint::at(pausepoints::CONVERSATION_DROPPED).await;
            return;
        }
        self.bind_monitor_terminals().await;
    }

    async fn bind_monitor_candidate(
        self: &Arc<Self>,
        source: &Arc<Monitor>,
        candidate: &Arc<Monitor>,
        outcome: ConversationOutcome,
    ) {
        let Some(proposed) = source.pending_conversation() else {
            return;
        };
        let (terminal, native) = (proposed.terminal.as_str(), &outcome.conversation);
        let showing = || self.terminals.showing(terminal).unwrap_or_default();
        let shown = match terminal {
            "" => outcome.session.as_str().to_owned(),
            _ => showing(),
        };
        let _lifecycles = self
            .lock_session_lifecycles([&*source.session(), &*shown])
            .await;
        let _ends = self.terminals.lock_end(shown.clone()).await;
        let current = source.candidate(native);
        let same = current.is_some_and(|current| Arc::ptr_eq(&current, candidate));
        if !same || source.pending_conversation() != Some(proposed.clone()) {
            return;
        }
        if !terminal.is_empty() && showing() != shown {
            return;
        }
        let store = self
            .store
            .across_profiles("binds a monitor candidate to its resolved session by id");
        if shown.is_empty() || store.session_conversation(&shown).await.native_id != *native {
            return;
        }
        let started = self
            .start_session_monitor_from(&shown, &source.session(), Some(candidate), None)
            .await;
        let Some(monitor) = started else { return };
        self.bind_monitor_title(&monitor).await;
        let path = attn_git::checkout::LocalPath::saved_here(
            &proposed.observation.transcript_path,
            "monitor runs on the session's machine",
        );
        monitor.ensure_transcript_watcher(path.as_str());
        if !source.settle_conversation(native, &monitor, "").await {
            return;
        }
        let (from, to) = (source.session(), monitor.session());
        if from == to {
            return;
        }
        if store.session(&from).await.is_none() {
            self.forget_monitor(&from).await;
        }
        pausepoint::at(pausepoints::CONVERSATION_CANDIDATE_BOUND).await;
        let (d, terminal) = (self.clone(), proposed.terminal.clone());
        self.life.go("successorStarted", async move {
            let started = TerminalEvent::Started {
                session: SessionID::new(monitor.session()),
                prompted: false,
            };
            d.terminal_event(terminal.as_str(), started).await;
        });
    }

    pub(crate) async fn monitor_in_terminal(
        self: &Arc<Self>,
        terminal: &str,
        session: &str,
    ) -> Option<Arc<Monitor>> {
        let registry = self.monitor_registry();
        let mut terminal = terminal.to_string();
        let caller = parse_server_caller(&terminal);
        if let Some(caller) = caller.filter(|caller| !caller.scope.is_empty()) {
            let monitor = registry.conversation(&caller.scope, &caller.conversation);
            if monitor.is_some() {
                return monitor;
            }
            if let Some(view) = self.view_of_caller(&terminal).await {
                terminal = view;
            }
        }
        registry
            .input(&terminal, self.session_monitor(session))
            .await
    }

    pub(crate) async fn bind_monitor_terminals(self: &Arc<Self>) {
        self.bind_monitor_terminals_skipping("").await;
    }

    pub(crate) async fn bind_monitor_terminals_skipping(self: &Arc<Self>, skip: &str) {
        for (_, source) in self.monitors.index.each() {
            self.bind_pending_conversation(&source).await;
        }
        for terminal in self.backend.terminal_ids() {
            self.resume_copied_terminal(&terminal).await;
        }
        for session in self
            .store
            .across_profiles("binds monitors for copied sessions across all profiles")
            .sessions("")
            .await
        {
            let id = session.id.as_str();
            if id != skip
                && self.copied_session(id).await
                && self.server_owns(id).await
                && self.session_monitor(id).is_none()
            {
                self.start_session_monitor(id).await;
            }
        }
    }

    async fn bind_pending_conversation(self: &Arc<Self>, source: &Arc<Monitor>) {
        let Some(proposed) = source.pending_conversation() else {
            return;
        };
        let native = proposed.observation.native_id;
        let Some(candidate) = source.candidate(&native) else {
            return;
        };
        let shown = match proposed.terminal.as_str() {
            "" => source.session(),
            terminal => self.terminals.showing(terminal).unwrap_or_default(),
        };
        if shown.is_empty()
            || self
                .store
                .across_profiles(
                    "checks whether the shown session now holds the pending conversation",
                )
                .session_conversation(&shown)
                .await
                .native_id
                != native
        {
            return;
        }
        let outcome = ConversationOutcome {
            conversation: native,
            session: SessionID::new(shown),
            ..ConversationOutcome::default()
        };
        self.bind_monitor_candidate(source, &candidate, outcome)
            .await;
    }

    async fn resume_copied_terminal(self: &Arc<Self>, terminal: &str) {
        let Some(shown) = self.terminals.showing(terminal) else {
            return;
        };
        if !self.copied_session(&shown).await || self.session_monitor(&shown).is_some() {
            return;
        }
        let store = self
            .store
            .across_profiles("resumes monitors for copied terminals across all profiles");
        if let Some(input) = self.monitor_registry().input(terminal, None).await {
            let session = input.session();
            if session.is_empty() || store.session(&session).await.is_some() {
                return;
            }
            self.forget_monitor(&session).await;
        }
        let info = self.backend.session_info(self.life.ctx(), terminal).await;
        if let Err(err) = &info {
            self.logf(&format!(
                "copied terminal {terminal}: read running state: {err}"
            ));
        }
        if let Some(session) = store.session(&shown).await {
            let live = LiveTerminal {
                terminal: terminal.into(),
                info: info.ok(),
            };
            self.resume_monitor(&session, live).await;
        }
    }
}
