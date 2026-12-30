//! A commit that fails is retried, and `After` runs after `publish_lock` is dropped.
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use attn_session_monitor::*;
use support::world::{HUB, Session, session};

mod support;

async fn working() -> Session {
    session(Policy::default()).await
}

async fn starts_work(session: &Session) {
    let working = Change::new(attn_protocol::SessionState::Working, Cause::LiveSignal);
    session.monitor.apply_state(working).await;
}

fn shows_work(session: &Session) -> bool {
    let shown = session.world.shown.lock();
    shown
        .last()
        .is_some_and(|view| view.record.core.state == attn_protocol::SessionState::Working)
}

fn conversation(id: &str) -> ConversationObservation {
    ConversationObservation {
        native_id: id.into(),
        ..ConversationObservation::default()
    }
}

async fn proposes(session: &Session) -> bool {
    let proposal = ConversationProposal::Observed;
    let next = conversation("next");
    let monitor = &session.monitor;
    let proposed = monitor.propose_conversation(next, proposal, "terminal", "");
    proposed.await.1
}

fn retries() {
    let hub = HUB.get().unwrap();
    hub.command("fire monitorSaveRetry", "fired monitorSaveRetry");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_state_that_was_not_saved_shows_once_a_retry_saves_it() {
    let session = working().await;
    *session.world.refuses_saves.lock() = true;
    starts_work(&session).await;
    assert!(!shows_work(&session));
    *session.world.refuses_saves.lock() = false;
    retries();
    assert!(shows_work(&session));
}

#[tokio::test(flavor = "multi_thread")]
async fn after_callback_can_reenter_publish_without_deadlocking() {
    let session = working().await;
    let monitor = session.monitor.clone();
    *session.world.after_commit.lock() = Some(Box::pin(async move {
        let idle = Change::new(attn_protocol::SessionState::Idle, Cause::LiveSignal);
        assert!(monitor.apply_state(idle).await);
    }));
    starts_work(&session).await;
    let states: Vec<attn_protocol::SessionState> = session
        .world
        .shown
        .lock()
        .iter()
        .map(|view| view.record.core.state.clone())
        .collect();
    assert_eq!(
        states,
        vec![
            attn_protocol::SessionState::Working,
            attn_protocol::SessionState::Idle
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_proposal_whose_pending_save_fails_reports_not_saved() {
    let session = working().await;
    *session.world.refuses_moves.lock() = true;
    assert!(!proposes(&session).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_proposal_when_the_daemon_ended_reports_not_saved() {
    let session = working().await;
    session.life.end();
    assert!(!proposes(&session).await);
}
