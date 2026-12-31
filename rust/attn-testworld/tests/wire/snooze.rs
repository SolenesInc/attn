use std::time::Duration;

use attn_protocol::Session;
use attn_protocol::go_values::STATE_WAITING_INPUT;
use attn_testworld::{
    CLAUDE, World, await_successor, queried_session, register_sessions, snooze_until,
};
use jiff::{Timestamp, ToSpan};

const MINUTE: Duration = Duration::from_secs(60);

#[test]
fn a_snooze_before_the_first_conversation_report_still_wakes() {
    let mut w = World::with_fake_terminals();
    let (app, cli) = (w.app(), w.client());
    let cwd = w.path("shop");
    let id = w.spawn(&app, CLAUDE, &cwd, |m| m.resume_picker = Some(true));
    let terminal = w.terminal(&id);
    cli.update_state(&terminal, STATE_WAITING_INPUT);
    app.await_session(&id, owes_a_turn);
    let deadline = w.now() + MINUTE;
    snooze_until(&app, &id, deadline);
    app.await_session(&id, |s| snoozed_until(s) == Some(deadline));
    let picked = w.claude_transcript(&cwd, "first-conversation");
    cli.observe_agent_conversation(&terminal, &picked);
    w.advance(from_to(w.now(), deadline));
    app.await_session(&id, |s| woke_at(s, deadline));
}

#[test]
fn a_cleared_conversations_snooze_still_wakes() {
    let mut w = World::with_fake_terminals();
    let (app, cli) = (w.app(), w.client());
    let cwd = w.path("shop");
    let first = w.spawn(&app, CLAUDE, &cwd, |_| {});
    let terminal = w.terminal(&first);
    for native in [w.fake_terminal(&first).as_str(), "after-clear"] {
        let transcript = w.claude_transcript(&cwd, native);
        cli.observe_agent_conversation(&terminal, &transcript);
    }
    let next = await_successor(&app, &first).id;
    cli.update_state(&terminal, STATE_WAITING_INPUT);
    app.await_session(next.as_str(), owes_a_turn);
    let deadline = w.now() + MINUTE;
    snooze_until(&app, next.as_str(), deadline);
    app.await_session(next.as_str(), |s| snoozed_until(s) == Some(deadline));
    w.advance(from_to(w.now(), deadline));
    app.await_session(next.as_str(), |s| woke_at(s, deadline));
}

#[test]
fn a_replaced_snooze_wakes_only_at_its_own_deadline() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    register_sessions(&w, &cli, &["s1"]);
    cli.update_state(&w.terminal("s1"), STATE_WAITING_INPUT);
    app.await_session("s1", owes_a_turn);

    let first = w.now() + MINUTE;
    let replacement = first + MINUTE;
    snooze_until(&app, "s1", first);
    app.await_session("s1", |s| snoozed_until(s) == Some(first));
    snooze_until(&app, "s1", replacement);
    app.await_session("s1", |s| snoozed_until(s) == Some(replacement));

    w.advance(MINUTE);
    let held = queried_session(&cli, "s1");
    assert_eq!(
        (snoozed_until(&held), owes_a_turn(&held)),
        (Some(replacement), false),
        "after the replaced deadline passed"
    );

    w.advance(from_to(w.now(), replacement));
    app.await_session("s1", |s| woke_at(s, replacement));
}

#[test]
fn snoozing_a_busy_session_keeps_the_deadline() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let session = w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let run = w.launched(&session);
    app.type_line(&session, "run the migration");
    run.prompted();
    app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::Working
    });

    let until = Timestamp::now() + 1.hour();
    snooze_until(&app, &session, until);
    let snoozed = app.await_session(&session, |s| snoozed_until(s) == Some(until));

    run.reply("Migrated. <!-- attn:state=idle -->");
    let finished =
        app.await_state_after(&snoozed, |s| s.state == attn_protocol::SessionState::Idle);
    assert_eq!(
        (snoozed_until(&finished), owes_a_turn(&finished)),
        (Some(until), false),
        "after the run finished"
    );
}

#[test]
fn a_pending_snooze_outlives_a_restart() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let session = w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let run = w.launched(&session);
    app.type_line(&session, "add a discount field");
    run.prompted();
    run.reply("Before or after tax? <!-- attn:state=waiting_input -->");
    app.await_session(&session, owes_a_turn);

    let until = Timestamp::now() + 1.hour();
    snooze_until(&app, &session, until);
    app.await_session(&session, |s| snoozed_until(s) == Some(until));

    w.restart();
    let app = w.app();
    let mut sessions = app.initial.sessions.iter().flatten();
    let got = sessions.find(|s| s.id.as_str() == session);
    let got = got.expect("the snoozed session did not come back after a restart");
    assert_eq!(
        (snoozed_until(got), owes_a_turn(got)),
        (Some(until), false),
        "after a restart"
    );
}

fn owes_a_turn(s: &Session) -> bool {
    s.turn_owed == Some(true)
}

fn snoozed_until(s: &Session) -> Option<Timestamp> {
    s.turn_snoozed_until.as_ref()?.parse().ok()
}

fn woke_at(s: &Session, deadline: Timestamp) -> bool {
    let opened = s.turn_opened_at.as_ref().and_then(|at| at.parse().ok());
    opened == Some(deadline) && owes_a_turn(s) && snoozed_until(s).is_none()
}

fn from_to(from: Timestamp, to: Timestamp) -> Duration {
    to.duration_since(from).unsigned_abs()
}
