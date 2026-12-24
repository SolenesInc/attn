//! A save that fails, or whose view is never shown, is let go of and tried again.
#![allow(clippy::disallowed_methods)]

use attn_session_monitor::*;
use support::world::{HUB, Session, session};

mod support;

async fn working() -> Session {
    let session = session(Policy::default()).await;
    session.world.held.lock().clear();
    session
}

async fn starts_work(session: &Session) {
    let working = Change::new("working", Cause::LiveSignal);
    session.monitor.apply_state(working).await;
}

fn shows_work(session: &Session) -> bool {
    let shown = session.world.shown.lock();
    shown
        .last()
        .is_some_and(|view| view.state.state == "working")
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
async fn a_save_is_let_go_of_when_its_view_was_not_shown() {
    let session = working().await;
    *session.world.refuses_views.lock() = true;
    starts_work(&session).await;
    assert_eq!(*session.world.held.lock(), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_save_is_let_go_of_when_the_proposal_beside_it_was_not_saved() {
    let session = working().await;
    *session.world.refuses_moves.lock() = true;
    assert!(!proposes(&session).await);
    assert_eq!(*session.world.held.lock(), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_save_is_let_go_of_when_the_daemon_ends_before_the_proposal_is_settled() {
    let session = working().await;
    session.life.end();
    assert!(!proposes(&session).await);
    assert_eq!(*session.world.held.lock(), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_monitor_that_stops_leaves_the_saves_of_the_next_one() {
    let session = working().await;
    starts_work(&session).await;
    let next = ("session".to_string(), "next".to_string(), 1);
    session.world.held.lock().push(next.clone());
    session.monitor.stop().await;
    assert_eq!(*session.world.held.lock(), [next]);
}
