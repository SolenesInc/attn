//! A session keeps why its newest run failed through each signal that is not of a newer run.
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use attn_session_monitor::*;
use support::world::{Session, session};

mod support;

async fn turn(session: &Session, state: &str, seq: u64, failure: &str) -> bool {
    let turn = LinkTurn {
        run: "run".into(),
        seq,
        failure: failure.into(),
        ..LinkTurn::default()
    };
    let change = Change::new(
        attn_protocol::SessionState::from_wire(state),
        Cause::LinkTurn(turn),
    );
    session.monitor.apply_state(change).await
}

fn shown(session: &Session) -> String {
    let shown = session.world.shown.lock();
    shown.last().unwrap().record.core.failure.clone()
}

async fn failed() -> Session {
    let session = session(Policy::default()).await;
    assert!(session.monitor.begin_run("plugin", "run", "route").await);
    turn(&session, "working", 1, "").await;
    turn(&session, "idle", 2, "signed_out").await;
    assert_eq!(shown(&session), "signed_out");
    session
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failure_goes_when_the_next_report_is_of_an_answer_with_work_left_in_the_background() {
    let session = failed().await;
    let answered = LinkTurn {
        run: "run".into(),
        seq: 3,
        ..LinkTurn::default()
    };
    assert!(session.monitor.rest_link(&answered, true, false).await);
    assert_eq!(shown(&session), "");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failure_stays_when_another_signal_moves_the_state() {
    let session = failed().await;
    let recovered = Change::new(attn_protocol::SessionState::Idle, Cause::StartupRecovery);
    session.monitor.apply_state(recovered).await;
    assert_eq!(shown(&session), "signed_out");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_report_from_before_the_failure_changes_nothing() {
    let session = failed().await;
    assert!(!turn(&session, "working", 1, "").await);
    let recovered = Change::new(attn_protocol::SessionState::Idle, Cause::StartupRecovery);
    session.monitor.apply_state(recovered).await;
    assert_eq!(shown(&session), "signed_out");
}
