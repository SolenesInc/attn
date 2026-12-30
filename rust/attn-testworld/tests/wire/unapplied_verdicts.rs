#![expect(
    clippy::disallowed_methods,
    reason = "test code writes transcript fixtures directly"
)]

use std::fs::OpenOptions;
use std::io::Write;
use std::time::Duration;

use attn_protocol::go_values::{STATE_IDLE, STATE_WAITING_INPUT, STATE_WORKING};
use attn_testworld::{
    CLAUDE, Client, OPENCODE, World, await_successor, queried_session, register_sessions,
};
use jiff::Timestamp;
use serde_json::json;

const CONVERSATION_DECISION: &str = "conversation-decision";
const SESSION_RESOLVER_PASS: &str = "session-resolver-pass";
const CLASSIFIER_VERDICT_REACHED: &str = "classifier-verdict-reached";
const CLASSIFIER_VERDICT_APPLIED: &str = "classifier-verdict-applied";

#[test]
fn an_agent_whose_question_was_judged_just_before_the_daemon_ended_is_owed_a_turn_after_it() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let first = w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let run = w.launched(&first);
    app.type_line(&first, "add a discount field");
    run.prompted();
    run.reply("The field is in. <!-- attn:state=waiting_input -->");
    app.await_session(&first, |s| s.turn_owed == Some(true));
    let terminal = app.terminal(&first);

    let decision = w.pause_at(CONVERSATION_DECISION);
    app.type_line(&first, "/clear");
    run.prompted();
    let _undecided = decision.held();
    let resolver = w.pause_at(SESSION_RESOLVER_PASS);
    app.type_line(&first, "fix the cart total");
    run.prompted();
    let _unresolved = resolver.held();
    let verdict = w.pause_at(CLASSIFIER_VERDICT_APPLIED);
    run.reply("With or without tax? <!-- attn:state=waiting_input -->");
    let _judged = verdict.held();
    save_the_undecided_conversation(&w, &terminal);
    w.kill();

    w.start();
    let app = w.app();
    resolver.held().release();
    decision.held().release();
    let next = await_successor(&app, &first);
    let waits = app.await_session(&next.id, |s| s.state == STATE_WAITING_INPUT);
    assert_eq!(waits.turn_owed, Some(true), "{waits:?}");
}

#[test]
fn a_late_verdict_from_an_earlier_turn_does_not_answer_the_next_turns_stop() {
    let mut w = World::with_fake_terminals();
    let (app, cli) = (w.app(), w.client());
    let cwd = w.path("shop");
    let session = w.spawn(&app, CLAUDE, &cwd, |_| {});
    let terminal = w.fake_terminal(&session);
    register_sessions(&w, &cli, &["probe"]);
    let probe = w.terminal("probe");
    let transcript = w.claude_transcript(&cwd, &terminal);
    cli.observe_agent_conversation(&terminal, &transcript);

    let first_asked = w.now();
    w.tell_program_status(&terminal, STATE_WORKING, Timestamp::now());
    cli.update_state(&terminal, STATE_WORKING);
    app.await_session(&session, |s| s.state == STATE_WORKING);

    w.elapse(Duration::from_secs(1));
    let first_replied = w.now();
    append_turn(
        &transcript.path,
        first_asked,
        first_replied,
        "turn-1",
        "Keep the old path? <!-- attn:state=waiting_input -->",
    );
    w.tell_program_status(&terminal, "done", Timestamp::now());

    w.elapse(Duration::from_secs(1));
    w.tell_program_status(&terminal, STATE_WORKING, Timestamp::now());

    w.elapse(Duration::from_secs(1));
    let verdicts = w.pause_every(CLASSIFIER_VERDICT_REACHED);
    let applied = w.pause_at(CLASSIFIER_VERDICT_APPLIED);
    cli.end_turn(&terminal);
    let first_verdict = verdicts.held();

    w.elapse(Duration::from_secs(1));
    let second_asked = w.now();
    cli.update_state(&terminal, STATE_WORKING);

    w.elapse(Duration::from_secs(1));
    first_verdict.release();
    applied.held().release();

    w.elapse(Duration::from_secs(1));
    let second_replied = w.now();
    append_turn(
        &transcript.path,
        second_asked,
        second_replied,
        "turn-2",
        "They approved. <!-- attn:state=idle -->",
    );
    w.tell_program_status(&terminal, "done", Timestamp::now());
    cli.end_turn(&terminal);
    let second_verdict = verdicts.held();

    flush_resolver(&w, &cli, &probe);
    assert_eq!(
        queried_session(&cli, &session).state,
        STATE_WORKING,
        "the earlier turn's late verdict answered the next turn's stop before its own verdict arrived"
    );

    second_verdict.release();
    verdicts.disarm();
    app.await_session(&session, |s| s.state == STATE_IDLE);
}

#[test]
fn a_late_verdict_finishing_after_the_next_stop_keeps_that_stops_classification_pending() {
    let mut w = World::with_fake_terminals();
    let (app, cli) = (w.app(), w.client());
    let cwd = w.path("shop");
    let session = w.spawn(&app, CLAUDE, &cwd, |_| {});
    let terminal = w.fake_terminal(&session);
    register_sessions(&w, &cli, &["probe"]);
    let probe = w.terminal("probe");
    let transcript = w.claude_transcript(&cwd, &terminal);
    cli.observe_agent_conversation(&terminal, &transcript);

    let first_asked = w.now();
    w.tell_program_status(&terminal, STATE_WORKING, Timestamp::now());
    cli.update_state(&terminal, STATE_WORKING);
    app.await_session(&session, |s| s.state == STATE_WORKING);

    w.elapse(Duration::from_secs(1));
    let first_replied = w.now();
    append_turn(
        &transcript.path,
        first_asked,
        first_replied,
        "turn-1",
        "Keep the old path? <!-- attn:state=waiting_input -->",
    );
    w.tell_program_status(&terminal, "done", Timestamp::now());

    w.elapse(Duration::from_secs(1));
    w.tell_program_status(&terminal, STATE_WORKING, Timestamp::now());

    w.elapse(Duration::from_secs(1));
    let verdicts = w.pause_every(CLASSIFIER_VERDICT_REACHED);
    let applied = w.pause_at(CLASSIFIER_VERDICT_APPLIED);
    cli.end_turn(&terminal);
    let first_verdict = verdicts.held();

    w.elapse(Duration::from_secs(1));
    let second_asked = w.now();
    cli.update_state(&terminal, STATE_WORKING);

    w.elapse(Duration::from_secs(1));
    let second_replied = w.now();
    append_turn(
        &transcript.path,
        second_asked,
        second_replied,
        "turn-2",
        "They approved. <!-- attn:state=idle -->",
    );
    w.tell_program_status(&terminal, "done", Timestamp::now());
    cli.end_turn(&terminal);
    let second_verdict = verdicts.held();

    w.elapse(Duration::from_secs(1));
    first_verdict.release();
    applied.held().release();

    flush_resolver(&w, &cli, &probe);
    assert_eq!(
        queried_session(&cli, &session).state,
        STATE_WORKING,
        "the earlier turn's late verdict applied or cleared the next turn's pending classification"
    );

    second_verdict.release();
    verdicts.disarm();
    app.await_session(&session, |s| s.state == STATE_IDLE);
}

#[test]
fn an_opencode_turn_waits_for_its_own_verdict_when_an_earlier_turns_verdict_finishes_late() {
    let mut w = World::new(&[OPENCODE]);
    let (app, cli) = (w.app(), w.client());
    register_sessions(&w, &cli, &["probe"]);
    let probe = w.terminal("probe");
    let session = w.spawn(&app, OPENCODE, &w.path("shop"), |_| {});
    let _ = app.terminal(&session);

    app.type_line(
        &session,
        "prompt say Warmup? <!-- attn:state=waiting_input -->",
    );
    app.await_session(&session, |s| s.state == STATE_WAITING_INPUT);

    let verdicts = w.pause_every(CLASSIFIER_VERDICT_REACHED);
    let applied = w.pause_at(CLASSIFIER_VERDICT_APPLIED);
    app.type_line(
        &session,
        "prompt say Ask? <!-- attn:state=waiting_input -->",
    );
    let first_verdict = verdicts.held();

    w.elapse(Duration::from_secs(1));
    app.type_line(&session, "prompt say Done. <!-- attn:state=idle -->");
    let second_verdict = verdicts.held();

    first_verdict.release();
    applied.held().release();

    flush_resolver(&w, &cli, &probe);
    assert_eq!(
        queried_session(&cli, &session).state,
        STATE_WORKING,
        "OpenCode settled early after an earlier turn's late verdict concluded"
    );

    second_verdict.release();
    verdicts.disarm();
    app.await_session(&session, |s| s.state == STATE_IDLE);
}

fn append_turn(path: &str, asked: Timestamp, replied: Timestamp, id: &str, text: &str) {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    writeln!(
        file,
        "{}",
        json!({"type": "user", "timestamp": asked.to_string(), "message": {"role": "user", "content": "next"}})
    )
    .unwrap();
    writeln!(
        file,
        "{}",
        json!({"type": "assistant", "uuid": id, "timestamp": replied.to_string(), "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}})
    )
    .unwrap();
}

fn flush_resolver(w: &World, cli: &Client, probe: &str) {
    let resolver = w.pause_every(SESSION_RESOLVER_PASS);
    cli.update_state(probe, STATE_WORKING);
    resolver.held().release();
    cli.update_state(probe, STATE_IDLE);
    resolver.held().release();
    resolver.disarm();
}

fn save_the_undecided_conversation(w: &World, terminal: &str) {
    w.client().end_turn(terminal);
}
