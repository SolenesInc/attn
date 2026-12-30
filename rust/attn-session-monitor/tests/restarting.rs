//! Restarting a monitor replaces its launch state and evidence together so the resolver never reads a previous run's exit.
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use attn_rt::clock;
use attn_session_monitor::*;
use support::world::{Gate, session};

mod support;

#[tokio::test(flavor = "multi_thread")]
async fn restarting_an_exited_monitor_never_resolves_the_previous_runs_exit() {
    let session = session(Policy::default()).await;
    let now = clock::process().wall();
    let exit = Exit {
        terminal: attn_harness::harness::TerminalID::new("terminal"),
        code: 42,
        at: Some(now),
        ..Exit::default()
    };
    assert!(session.monitor.report_exit(exit).await);
    session.monitor.record_process_exit().await;
    assert_eq!(
        session
            .world
            .shown
            .lock()
            .last()
            .unwrap()
            .record
            .core
            .state_reason,
        "process_exited"
    );

    session.world.shown.lock().clear();
    let gate = Gate::new();
    *session.world.after_view.lock() = Some(gate.clone());

    let mut launch = Launch {
        known: true,
        agent: "shell".into(),
        ..Launch::default()
    };
    launch.record.core.state = attn_protocol::SessionState::Idle;

    let restarting = session.monitor.restart(launch, Evidence::default());
    let resolving = async {
        gate.reached().await;
        session.monitor.recompute().await;
        gate.open();
    };
    tokio::join!(restarting, resolving);
    session.monitor.recompute().await;

    let shown = session.world.shown.lock();
    assert!(
        !shown.is_empty(),
        "restart should publish the refreshed view"
    );
    for view in shown.iter() {
        assert_ne!(
            view.record.core.state_reason, "process_exited",
            "restart exposed the previous run's process_exited reason: {view:?}"
        );
    }
}
