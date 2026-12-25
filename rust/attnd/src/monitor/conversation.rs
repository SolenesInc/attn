use std::sync::Arc;

use attn_harness::harness::{TerminalEvent, parse_server_caller};
use attn_rt::pausepoint;
use attn_session_monitor::{
    Conversation, ConversationOutcome, ConversationOutcomeKind, ConversationProposal, Monitor,
};

use crate::daemon::Daemon;
use crate::pausepoints;
use crate::sessions::awaited::{ConversationTransition, LiveTerminal};

fn still_pending(source: Option<&Arc<Monitor>>, proposed: &Conversation) -> bool {
    let Some(source) = source else { return true };
    source.pending_conversation().unwrap_or_default() == *proposed
}

impl Daemon {
    pub(crate) async fn resolve_monitor_conversation(
        self: &Arc<Self>,
        session: &str,
        proposed: &Conversation,
        source: Option<&Arc<Monitor>>,
    ) -> ConversationOutcome {
        let (terminal, observed) = (&*proposed.terminal, &proposed.observation);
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
            session: String::new(),
            reason: "conversation move was refused".into(),
        };
        let before = shown();
        let held = self.store.session_conversation(&before).await.native_id;
        let _lifecycle;
        let accepted = if terminal.is_empty() {
            _lifecycle = self.lock_session_lifecycles([session]).await;
            if !still_pending(source, proposed) || self.store.session(session).await.is_none() {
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
        outcome.session.clone_from(&after);
        if !accepted && self.store.session_conversation(&after).await.native_id != *native {
            return outcome;
        }
        outcome.reason = String::new();
        outcome.kind = Some(match &held {
            held if held.is_empty() || held == native => ConversationOutcomeKind::Bound,
            _ => ConversationOutcomeKind::InPlace,
        });
        if after != before {
            let current = self.store.session(&after).await;
            let succeeds = current.and_then(|current| current.succeeds);
            outcome.kind = Some(match succeeds.as_deref().unwrap_or_default() == session {
                true => ConversationOutcomeKind::Opened,
                false => ConversationOutcomeKind::Shows,
            });
        }
        outcome
    }

    pub(super) async fn conversation_applied(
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
        let (terminal, native) = (&*proposed.terminal, &outcome.conversation);
        let showing = || self.terminals.showing(terminal).unwrap_or_default();
        let shown = match terminal {
            "" => outcome.session.clone(),
            _ => showing(),
        };
        let _lifecycles = self
            .lock_session_lifecycles([&*source.session(), &*shown])
            .await;
        let _ends = self.terminals.lock_end(shown.clone()).await;
        let current = source.candidate(native);
        let same = current.is_some_and(|current| Arc::ptr_eq(&current, candidate));
        if !same || !still_pending(Some(source), &proposed) {
            return;
        }
        if !terminal.is_empty() && showing() != shown {
            return;
        }
        if shown.is_empty() || self.store.session_conversation(&shown).await.native_id != *native {
            return;
        }
        let started = self
            .start_session_monitor_from(&shown, &source.session(), Some(candidate))
            .await;
        let Some(monitor) = started else { return };
        self.bind_monitor_title(&monitor).await;
        monitor.ensure_transcript_watcher(&proposed.observation.transcript_path);
        if !source.settle_conversation(native, &monitor, "").await {
            return;
        }
        let (from, to) = (source.session(), monitor.session());
        if from == to {
            return;
        }
        if self.store.session(&from).await.is_none() {
            self.forget_monitor(&from).await;
        }
        pausepoint::at(pausepoints::CONVERSATION_CANDIDATE_BOUND).await;
        let (d, terminal) = (self.clone(), proposed.terminal.clone());
        self.life.go("successorStarted", async move {
            let started = TerminalEvent::Started {
                session: monitor.session(),
                prompted: false,
            };
            d.terminal_event(&terminal, started).await;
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
        for (_, source) in self.monitor.index.each() {
            self.bind_pending_conversation(&source).await;
        }
        for terminal in self.backend.terminal_ids() {
            self.resume_copied_terminal(&terminal).await;
        }
        for session in self.store.sessions("").await {
            let id = &*session.id;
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
        let shown = match &*proposed.terminal {
            "" => source.session(),
            terminal => self.terminals.showing(terminal).unwrap_or_default(),
        };
        if shown.is_empty() || self.store.session_conversation(&shown).await.native_id != native {
            return;
        }
        let outcome = ConversationOutcome {
            conversation: native,
            session: shown,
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
        if let Some(input) = self.monitor_registry().input(terminal, None).await {
            let session = input.session();
            if session.is_empty() || self.store.session(&session).await.is_some() {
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
        if let Some(session) = self.store.session(&shown).await {
            let live = LiveTerminal {
                terminal: terminal.into(),
                info: info.ok(),
            };
            self.resume_monitor(&session, live).await;
        }
    }
}
