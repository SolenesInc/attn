use std::time::Duration;

use attn_protocol::go_values::{
    STATE_IDLE, STATE_PENDING_APPROVAL, STATE_WAITING_INPUT, STATE_WORKING,
};
use attn_testworld::{CLAUDE, World, queried_session};
use jiff::Timestamp;

const TERMINAL_STATE_READ: &str = "terminal-state-read";
const RECOVERED_TERMINAL_READ: &str = "recovered-terminal-read";

#[test]
fn an_agent_goes_on_working_when_its_terminals_earlier_state_arrives_late() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let agents = ["shop", "bakery"].map(|name| {
        let session = w.spawn(&app, CLAUDE, &w.path(name), |_| {});
        let run = w.launched(&session);
        app.await_session(&session, |s| s.state == attn_protocol::SessionState::Idle);
        (session, run)
    });
    let read = w.pause_at(TERMINAL_STATE_READ);
    w.restart();
    let app = w.app();
    let held = read.held();

    for (session, run) in &agents {
        app.type_line(session, "run the migration");
        run.prompted();
        app.await_session(session, |s| s.state == attn_protocol::SessionState::Working);
    }
    w.settle();
    held.release();
    w.advance(Duration::from_mins(15));

    for (session, _) in &agents {
        assert_eq!(
            queried_session(&w.client(), session).state,
            attn_protocol::SessionState::Working
        );
    }
}

#[test]
fn an_agent_goes_on_working_when_its_terminals_host_repeats_an_earlier_state() {
    let mut w = World::with_fake_terminals();
    let app = w.app();
    let session = w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let terminal = w.fake_terminal(&session);
    let idle_at = Timestamp::now();
    w.tell_program_status(&terminal, STATE_IDLE, idle_at);
    app.await_session(&session, |s| s.state == attn_protocol::SessionState::Idle);
    w.client().update_state(&terminal, STATE_WORKING);
    w.tell_program_status(&terminal, STATE_WORKING, Timestamp::now());
    app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::Working
    });

    w.tell_program_status(&terminal, STATE_IDLE, idle_at);
    w.advance(Duration::from_mins(15));

    assert_eq!(
        queried_session(&w.client(), &session).state,
        attn_protocol::SessionState::Working
    );
}

#[test]
fn an_agent_that_starts_working_while_the_daemon_recovers_its_terminal_goes_on_working() {
    let mut w = World::with_fake_terminals();
    let app = w.app();
    let session = w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let terminal = w.fake_terminal(&session);
    w.tell_program_status(&terminal, STATE_IDLE, Timestamp::now());
    app.await_session(&session, |s| s.state == attn_protocol::SessionState::Idle);
    let read = w.pause_at(RECOVERED_TERMINAL_READ);
    w.restart();
    let held = read.held();

    w.tell_program_status(&terminal, STATE_WORKING, Timestamp::now());
    held.release();
    w.advance(Duration::from_mins(15));

    assert_eq!(
        queried_session(&w.client(), &session).state,
        attn_protocol::SessionState::Working
    );
}

#[test]
fn a_question_that_the_daemon_recovers_gives_way_to_what_its_agent_reported_meanwhile() {
    for reported in [STATE_WORKING, STATE_PENDING_APPROVAL] {
        let mut w = World::with_fake_terminals();
        let app = w.app();
        let session = w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
        let terminal = w.fake_terminal(&session);
        w.client().update_state(&terminal, STATE_WORKING);
        app.await_session(&session, |s| {
            s.state == attn_protocol::SessionState::Working
        });
        w.client().update_state(&terminal, STATE_WAITING_INPUT);
        app.await_session(&session, |s| {
            s.state == attn_protocol::SessionState::WaitingInput
        });
        w.advance(Duration::from_hours(1));
        let read = w.pause_at(RECOVERED_TERMINAL_READ);
        w.restart();
        let held = read.held();

        w.client().update_state(&terminal, reported);
        held.release();
        w.settle();

        assert_eq!(
            queried_session(&w.client(), &session).state.as_str(),
            reported
        );
    }
}

#[test]
fn an_agent_works_when_its_title_says_so_as_its_program_clears_its_status() {
    let mut w = World::with_fake_terminals();
    let app = w.app();
    let session = w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let terminal = w.fake_terminal(&session);
    w.tell_program_status(&terminal, STATE_IDLE, Timestamp::now());
    app.await_session(&session, |s| s.state == attn_protocol::SessionState::Idle);

    let first_read = Timestamp::now();
    let last_read = Timestamp::now();
    w.tell_program_status(&terminal, "clear", last_read);
    w.tell_heartbeat(&terminal, "busy", first_read);
    w.settle();

    assert_eq!(
        queried_session(&w.client(), &session).state,
        attn_protocol::SessionState::Working
    );
}

#[test]
fn an_approval_or_question_survives_an_earlier_working_signal_replayed_during_recovery() {
    let mut w = World::with_fake_terminals();
    let app = w.app();
    let sessions = [
        ("asking", STATE_PENDING_APPROVAL),
        ("waiting", STATE_WAITING_INPUT),
    ]
    .map(|(name, waiting)| {
        let session = w.spawn(&app, CLAUDE, &w.path(name), |_| {});
        let terminal = w.fake_terminal(&session);
        let working_at = Timestamp::now();
        w.tell_program_status(&terminal, STATE_WORKING, working_at);
        app.await_session(&session, |s| {
            s.state == attn_protocol::SessionState::Working
        });
        w.advance(Duration::from_secs(1));
        w.client().update_state(&terminal, waiting);
        app.await_session(&session, |s| s.state.as_str() == waiting);
        (session, terminal, working_at, waiting)
    });
    let read = w.pause_at(RECOVERED_TERMINAL_READ);
    w.restart();
    let first = read.held();

    for (_, terminal, working_at, _) in &sessions {
        w.tell_program_status(terminal, STATE_WORKING, *working_at);
    }
    first.release();
    w.settle();

    for (session, _, _, waiting) in &sessions {
        assert_eq!(
            queried_session(&w.client(), session).state.as_str(),
            *waiting
        );
    }
}
