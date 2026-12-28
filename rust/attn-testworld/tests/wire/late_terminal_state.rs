use std::time::Duration;

use attn_protocol::go_values::{STATE_IDLE, STATE_WORKING};
use attn_testworld::{CLAUDE, World, queried_session};

const TERMINAL_STATE_READ: &str = "terminal-state-read";

#[test]
fn an_agent_goes_on_working_when_its_terminals_earlier_state_arrives_late() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let agents = ["shop", "bakery"].map(|name| {
        let session = w.spawn(&app, CLAUDE, &w.path(name), |_| {});
        let run = w.launched(&session);
        app.await_session(&session, |s| s.state == STATE_IDLE);
        (session, run)
    });
    let read = w.pause_at(TERMINAL_STATE_READ);
    w.restart();
    let app = w.app();
    let held = read.held();

    for (session, run) in &agents {
        app.type_line(session, "run the migration");
        run.prompted();
        app.await_session(session, |s| s.state == STATE_WORKING);
    }
    w.settle();
    held.release();
    w.advance(Duration::from_mins(15));

    for (session, _) in &agents {
        assert_eq!(queried_session(&w.client(), session).state, STATE_WORKING);
    }
}
