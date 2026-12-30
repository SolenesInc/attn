//! A fresh session that is offered two conversations before the first is settled goes on in the first alone.
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::sync::Arc;

use attn_session_monitor::*;
use support::world::{Session, session_in};

mod support;

fn observation(id: &str) -> ConversationObservation {
    ConversationObservation {
        native_id: id.into(),
        ..ConversationObservation::default()
    }
}

fn kept(id: &str) -> SavedConversation {
    SavedConversation {
        conversation: Conversation {
            observation: observation(id),
            proposal: ConversationProposal::Observed,
            terminal: attn_harness::harness::TerminalID::new("terminal"),
            run: String::new(),
        },
        progress: None,
    }
}

async fn propose(monitor: &Arc<Monitor>, id: &str) {
    let proposal = ConversationProposal::Observed;
    let proposed = monitor.propose_conversation(observation(id), proposal, "terminal", "");
    assert!(proposed.await.1);
}

fn start(session: &str, conversation: &str, candidate: Arc<Monitor>) -> Start {
    Start {
        session: attn_harness::harness::SessionID::new(session),
        terminal: attn_harness::harness::TerminalID::new("terminal"),
        conversation: conversation.into(),
        linked: false,
        candidate: Some(candidate),
        saved: Some(View::default()),
        fresh_cost: false,
        launch: Box::pin(async { Launch::default() }),
        policy: Policy::default(),
        on_start: None,
    }
}

/// Settles the first conversation on the session and the second on its successor, as the daemon does.
async fn each_session_gets_its_own_monitor(session: &Session) {
    let Session {
        registry, monitor, ..
    } = session;
    let first = monitor
        .pending_conversation()
        .unwrap()
        .observation
        .native_id;
    let candidate = monitor.candidate(&first).unwrap();
    assert!(Arc::ptr_eq(&candidate, monitor));
    let goes_on = start("session", &first, candidate);
    assert!(registry.reuse(Some(monitor), goes_on).await);
    assert!(monitor.settle_conversation(&first, monitor, "").await);

    let second = monitor
        .pending_conversation()
        .unwrap()
        .observation
        .native_id;
    assert_ne!(first, second);
    let candidate = monitor.candidate(&second).unwrap();
    let successor = registry
        .start(None, start("successor", &second, candidate))
        .await;
    assert!(monitor.settle_conversation(&second, &successor, "").await);

    assert_eq!(monitor.session(), "session");
    assert_eq!(monitor.session_facts().await.conversation, first);
    assert_eq!(successor.session(), "successor");
    assert_eq!(successor.session_facts().await.conversation, second);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_proposed_after_another_gets_a_monitor_of_its_own() {
    let session = session_in("", Vec::new(), Policy::default()).await;
    propose(&session.monitor, "first").await;
    propose(&session.monitor, "second").await;
    each_session_gets_its_own_monitor(&session).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_of_two_conversations_proposed_at_once_gets_a_monitor_of_its_own() {
    let session = session_in("", Vec::new(), Policy::default()).await;
    let monitor = &session.monitor;
    tokio::join!(propose(monitor, "first"), propose(monitor, "second"));
    each_session_gets_its_own_monitor(&session).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_second_of_two_kept_conversations_gets_a_monitor_of_its_own() {
    let pending = vec![kept("first"), kept("second")];
    let session = session_in("", pending, Policy::default()).await;
    for (candidate, _, recomputes) in session.monitor.rebuild_candidates().await {
        if recomputes {
            candidate.recompute().await;
        }
    }
    each_session_gets_its_own_monitor(&session).await;
}
