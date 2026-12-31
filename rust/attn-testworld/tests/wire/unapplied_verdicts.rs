#![expect(
    clippy::disallowed_methods,
    reason = "test code writes transcript fixtures directly"
)]

use std::fs::OpenOptions;
use std::io::Write;
use std::time::Duration;

use attn_protocol::SessionClosedMessage;
use attn_protocol::go_values::{
    STATE_IDLE, STATE_PENDING_APPROVAL, STATE_WAITING_INPUT, STATE_WORKING,
};
use attn_testworld::{
    CLAUDE, CODEX, OPENCODE, World, await_successor, queried_session, settle_turn,
};
use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension};
use serde_json::json;

const CONVERSATION_DECISION: &str = "conversation-decision";
const CONVERSATION_MOVE_SAVED: &str = "conversation-move-saved";
const CONVERSATION_RECEIPT_AWAITED: &str = "conversation-receipt-awaited";
const MONITOR_WORKING_PUBLISHING: &str = "monitor-working-publishing";
const PROGRAM_SETTLED_RECORDED: &str = "program-settled-recorded";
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

    let decision = w.pause_at(CONVERSATION_DECISION);
    app.type_line(&first, "/clear");
    run.prompted();
    let _undecided = decision.held();
    app.type_line(&first, "fix the cart total");
    run.prompted();
    let verdict = w.pause_at(CLASSIFIER_VERDICT_APPLIED);
    run.reply("With or without tax? <!-- attn:state=waiting_input -->");
    let _judged = verdict.held();
    w.kill();

    w.start();
    let app = w.app();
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
    let transcript = w.claude_transcript(&cwd, &terminal);
    cli.observe_agent_conversation(&terminal, &transcript);

    let first_asked = w.wall();
    w.tell_program_status(&terminal, STATE_WORKING, Timestamp::now());
    cli.update_state(&terminal, STATE_WORKING);
    app.await_session(&session, |s| s.state == STATE_WORKING);

    w.elapse(Duration::from_secs(1));
    let first_replied = w.wall();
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
    let second_asked = w.wall();
    cli.update_state(&terminal, STATE_WORKING);

    w.elapse(Duration::from_secs(1));
    first_verdict.release();
    applied.held().release();

    w.elapse(Duration::from_secs(1));
    let second_replied = w.wall();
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
    let transcript = w.claude_transcript(&cwd, &terminal);
    cli.observe_agent_conversation(&terminal, &transcript);

    let first_asked = w.wall();
    w.tell_program_status(&terminal, STATE_WORKING, Timestamp::now());
    cli.update_state(&terminal, STATE_WORKING);
    app.await_session(&session, |s| s.state == STATE_WORKING);

    w.elapse(Duration::from_secs(1));
    let first_replied = w.wall();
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
    let second_asked = w.wall();
    cli.update_state(&terminal, STATE_WORKING);

    w.elapse(Duration::from_secs(1));
    let second_replied = w.wall();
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

    assert_eq!(
        queried_session(&cli, &session).state,
        STATE_WORKING,
        "OpenCode settled early after an earlier turn's late verdict concluded"
    );

    second_verdict.release();
    verdicts.disarm();
    app.await_session(&session, |s| s.state == STATE_IDLE);
}

#[test]
fn a_codex_turn_waits_for_its_own_verdict_when_an_earlier_turns_verdict_finishes_late() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    let shop = w.path("shop");
    w.set_codex_folder_trust(&shop, "trusted");
    let session = w.spawn(&app, CODEX, &shop, |_| {});
    let terminal = app.terminal(&session);
    let run = w.launched_in(&terminal);

    app.type_line(&session, "warmup");
    run.prompted();
    run.reply("Warmup? <!-- attn:state=waiting_input -->");
    app.await_session(&session, |s| s.state == STATE_WAITING_INPUT);

    let verdicts = w.pause_every(CLASSIFIER_VERDICT_REACHED);
    let applied = w.pause_at(CLASSIFIER_VERDICT_APPLIED);
    app.type_line(&session, "ask first");
    run.prompted();
    run.reply("Ask? <!-- attn:state=waiting_input -->");
    let first_verdict = verdicts.held();

    w.elapse(Duration::from_secs(1));
    app.type_line(&session, "finish second");
    run.prompted();
    run.reply("Done. <!-- attn:state=idle -->");
    let second_verdict = verdicts.held();

    first_verdict.release();
    applied.held().release();

    assert_eq!(
        queried_session(&cli, &session).state,
        STATE_WORKING,
        "Codex settled early after an earlier turn's late verdict concluded"
    );

    second_verdict.release();
    verdicts.disarm();
    app.await_session(&session, |s| s.state == STATE_IDLE);
}

#[test]
fn an_agent_waiting_on_a_harness_question_keeps_waiting_and_its_turn_dismissal_when_its_terminal_is_lost()
 {
    let mut w = World::new(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    let shop = w.path("shop");

    let mut before = Vec::new();
    for dismissed in [false, true] {
        let id = w.spawn(&app, CLAUDE, &shop, |_| {});
        let terminal = app.terminal(&id);
        let run = w.launched(&id);
        app.type_line(&id, "warmup");
        run.prompted();
        run.reply("Ready. <!-- attn:state=idle -->");
        app.await_session(&id, |s| s.state == STATE_IDLE);
        settle_turn(&app, &id);

        w.elapse(Duration::from_secs(2));
        app.type_line(&id, "ask which target to deploy");
        run.prompted();
        cli.update_state(&terminal, STATE_WAITING_INPUT);
        let mut waiting = app.await_session(&id, |s| {
            s.state == STATE_WAITING_INPUT
                && s.state_reason.as_deref() == Some("question_open")
                && s.turn_owed == Some(true)
        });
        if dismissed {
            settle_turn(&app, &id);
            waiting = app.await_session(&id, |s| {
                s.state == STATE_WAITING_INPUT
                    && s.state_since == waiting.state_since
                    && !s.turn_owed.unwrap_or(false)
            });
        }
        before.push((id, terminal, waiting, dismissed));
    }

    w.kill();
    w.end_hosts();
    w.elapse(Duration::from_secs(5));
    w.start();
    let after = w.app();
    let after_cli = w.client();

    let mut failures = Vec::new();
    for (id, _terminal, want, dismissed) in &before {
        let _run = w.launched(id);
        let settled = after.await_session(id, |s| {
            (s.state == STATE_WAITING_INPUT || s.state == STATE_IDLE)
                && s.state_updated_at > want.state_updated_at
        });
        let shown = queried_session(&after_cli, id);
        let want_owed = !*dismissed;
        let settled_owed = settled.turn_owed.unwrap_or(false);
        let shown_owed = shown.turn_owed.unwrap_or(false);
        if settled.state != STATE_WAITING_INPUT
            || settled.state_since != want.state_since
            || settled_owed != want_owed
            || shown.state != STATE_WAITING_INPUT
            || shown.state_since != want.state_since
            || shown_owed != want_owed
        {
            failures.push(format!(
                "dismissed={dismissed}: settled=(state={}, reason={:?}, since={}, owed={settled_owed}) shown=(state={}, since={}, owed={shown_owed}), want=(state=waiting_input, since={}, owed={want_owed})",
                settled.state,
                settled.state_reason,
                settled.state_since,
                shown.state,
                shown.state_since,
                want.state_since,
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "lost terminal did not preserve non-verdict waiting_input:\n{}",
        failures.join("\n")
    );
}

#[test]
fn a_background_approval_after_a_verdict_settles_with_a_new_turn_and_timestamp() {
    let mut w = World::with_fake_terminals();
    let (app, cli) = (w.app(), w.client());
    let cwd = w.path("shop");
    let session = w.spawn(&app, CLAUDE, &cwd, |_| {});
    let terminal = w.fake_terminal(&session);
    let transcript = w.claude_transcript(&cwd, &terminal);
    cli.observe_agent_conversation(&terminal, &transcript);

    let asked = w.wall();
    w.tell_program_status(&terminal, STATE_WORKING, Timestamp::now());
    cli.update_state(&terminal, STATE_WORKING);
    app.await_session(&session, |s| s.state == STATE_WORKING);

    w.elapse(Duration::from_secs(1));
    let replied = w.wall();
    append_turn(
        &transcript.path,
        asked,
        replied,
        "turn-1",
        "Done while background checks run. <!-- attn:state=idle -->",
    );
    w.tell_program_status(&terminal, "done", Timestamp::now());
    cli.end_turn(&terminal);
    let first = app.await_session(&session, |s| {
        s.state == STATE_IDLE && s.state_reason.as_deref() == Some("classifier_verdict")
    });
    settle_turn(&app, &session);
    app.await_session(&session, |s| {
        s.state == STATE_IDLE && !s.turn_owed.unwrap_or(false)
    });

    w.elapse(Duration::from_secs(5));
    cli.update_state(&terminal, STATE_PENDING_APPROVAL);
    app.await_session(&session, |s| s.state == STATE_PENDING_APPROVAL);

    w.elapse(Duration::from_secs(5));
    w.tell_program_status(&terminal, "done", Timestamp::now());
    let second = app.await_session(&session, |s| {
        s.state == STATE_IDLE
            && s.state_reason.as_deref() == Some("classifier_verdict")
            && s.state_updated_at > first.state_updated_at
    });
    assert!(
        second.state_since > first.state_since,
        "settling after a background approval inside a living run must stamp a new state_since: first={}, second={}",
        first.state_since,
        second.state_since
    );
    assert_eq!(
        second.turn_owed,
        Some(true),
        "settling after a background approval inside a living run must open a new turn: {second:?}"
    );
}

#[test]
fn a_verdict_arriving_during_an_idle_compaction_stands_after_it_ends() {
    let mut w = World::with_fake_terminals();
    let (app, cli) = (w.app(), w.client());
    let cwd = w.path("shop");
    let session = w.spawn(&app, CLAUDE, &cwd, |_| {});
    let terminal = w.fake_terminal(&session);
    let transcript = w.claude_transcript(&cwd, &terminal);
    cli.observe_agent_conversation(&terminal, &transcript);

    let asked = w.wall();
    w.tell_program_status(&terminal, STATE_WORKING, Timestamp::now());
    cli.update_state(&terminal, STATE_WORKING);
    let working = app.await_session(&session, |s| s.state == STATE_WORKING);

    w.elapse(Duration::from_secs(1));
    let replied = w.wall();
    append_turn(
        &transcript.path,
        asked,
        replied,
        "turn-1",
        "Which environment should I target? <!-- attn:state=waiting_input -->",
    );
    let verdict = w.pause_at(CLASSIFIER_VERDICT_REACHED);
    let applied = w.pause_at(CLASSIFIER_VERDICT_APPLIED);
    w.tell_program_status(&terminal, "done", Timestamp::now());
    cli.end_turn(&terminal);
    let held_verdict = verdict.held();

    w.elapse(Duration::from_secs(1));
    cli.record_compaction(&terminal, true, "auto");
    w.tell_program_status(&terminal, STATE_WORKING, Timestamp::now());

    held_verdict.release();
    applied.held().release();

    w.elapse(Duration::from_secs(40));
    cli.record_compaction(&terminal, false, "auto");
    w.tell_program_status(&terminal, "done", Timestamp::now());

    let settled = app.await_state_after(&working, |s| s.state != STATE_WORKING);
    assert_eq!(
        settled.state, STATE_WAITING_INPUT,
        "verdict that arrived during idle compaction was dropped: state={}, reason={:?}",
        settled.state, settled.state_reason
    );
    assert_eq!(
        settled.state_reason.as_deref(),
        Some("classifier_verdict"),
        "{settled:?}"
    );
}

#[test]
fn a_restart_while_working_after_a_verdict_does_not_bring_back_waiting() {
    let mut w = World::with_fake_terminals();
    let (app, cli) = (w.app(), w.client());
    let cwd = w.path("shop");
    let session = w.spawn(&app, CLAUDE, &cwd, |_| {});
    let terminal = w.fake_terminal(&session);
    let transcript = w.claude_transcript(&cwd, &terminal);
    cli.observe_agent_conversation(&terminal, &transcript);

    let asked = w.wall();
    w.tell_program_status(&terminal, STATE_WORKING, Timestamp::now());
    cli.update_state(&terminal, STATE_WORKING);
    app.await_session(&session, |s| s.state == STATE_WORKING);

    w.elapse(Duration::from_secs(1));
    let replied = w.wall();
    append_turn(
        &transcript.path,
        asked,
        replied,
        "turn-1",
        "Which one? <!-- attn:state=waiting_input -->",
    );
    w.tell_program_status(&terminal, "done", Timestamp::now());
    cli.end_turn(&terminal);
    let waiting = app.await_session(&session, |s| {
        s.state == STATE_WAITING_INPUT && s.state_reason.as_deref() == Some("classifier_verdict")
    });

    w.elapse(Duration::from_secs(2));
    w.tell_program_status(&terminal, STATE_WORKING, Timestamp::now());
    let working = app.await_session(&session, |s| {
        s.state == STATE_WORKING && s.state_updated_at > waiting.state_updated_at
    });

    w.stop();
    w.end_hosts();
    w.elapse(Duration::from_secs(2));
    w.start();

    let after = w.app();
    let after_cli = w.client();
    let revived_terminal = w.fake_terminal(&session);
    w.tell_program_status(&revived_terminal, "done", Timestamp::now());
    let settled = after.await_shown(&session, |s| {
        (s.state == STATE_IDLE || s.state == STATE_WAITING_INPUT)
            && s.state_updated_at > working.state_updated_at
    });
    let shown = queried_session(&after_cli, &session);
    assert_eq!(
        settled.state, STATE_IDLE,
        "superseded waiting verdict came back after restarting while working: settled=(state={}, reason={:?}) shown=(state={}, reason={:?})",
        settled.state, settled.state_reason, shown.state, shown.state_reason
    );
    assert_eq!(shown.state, STATE_IDLE, "{shown:?}");
    assert_ne!(
        shown.state_reason.as_deref(),
        Some("classifier_verdict"),
        "{shown:?}"
    );
}

#[test]
fn a_stop_with_background_work_and_a_fast_run_emit_no_spurious_intermediate_states() {
    let mut w = World::new(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    let session = w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let terminal = app.terminal(&session);
    let run = w.launched(&session);
    app.await_session(&session, |s| s.state == STATE_IDLE);
    settle_turn(&app, &session);
    app.await_session(&session, |s| {
        s.state == STATE_IDLE && !s.turn_owed.unwrap_or(false)
    });

    app.type_line(&session, "start the watcher");
    run.prompted();
    app.await_session(&session, |s| s.state == STATE_WORKING);

    let bg_watcher = w.app();
    let applied = w.pause_at(CLASSIFIER_VERDICT_APPLIED);
    run.reply_leaving_background_work("Watcher running in background.", "watch tests");
    applied.held().release();
    let parked = bg_watcher.await_session(&session, |s| {
        s.state == STATE_WORKING && s.state_reason.as_deref() == Some("background_work")
    });
    assert_ne!(parked.turn_owed, Some(true), "{parked:?}");
    let bg_frames = bg_watcher.session_history(&session);
    assert!(
        bg_frames
            .iter()
            .all(|s| s.state == STATE_WORKING && s.turn_owed != Some(true)),
        "stop with background work emitted a spurious intermediate frame: {bg_frames:?}"
    );

    app.type_line(&session, "finish up");
    run.prompted();
    run.reply("All done. <!-- attn:state=idle -->");
    let owed = app.await_state_after(&parked, |s| {
        s.state == STATE_IDLE && s.turn_owed == Some(true)
    });
    settle_turn(&app, &session);
    let settled = app.await_session(&session, |s| {
        s.state == STATE_IDLE && s.state_since == owed.state_since && !s.turn_owed.unwrap_or(false)
    });

    let fast_watcher = w.app();
    let publishing = w.pause_at(MONITOR_WORKING_PUBLISHING);
    let classifying = w.pause_at(CLASSIFIER_VERDICT_REACHED);
    let applied = w.pause_at(CLASSIFIER_VERDICT_APPLIED);
    let working_cli = w.client();
    let working_terminal = terminal.clone();
    let working_thread = std::thread::spawn(move || {
        working_cli.update_state(&working_terminal, STATE_WORKING);
    });
    let held_working = publishing.held();

    app.type_line(&session, "quick question");
    run.prompted();
    let ended = w.pause_at(PROGRAM_SETTLED_RECORDED);
    run.reply("Fast answer. <!-- attn:state=idle -->");
    ended.held().release();
    let verdict = classifying.held();
    held_working.release();
    working_thread.join().unwrap();
    assert_eq!(
        queried_session(&cli, &session).state,
        STATE_IDLE,
        "fast run flashed working while verdict was pending"
    );

    w.elapse(Duration::from_secs(1));
    verdict.release();
    applied.held().release();
    let answered =
        fast_watcher.await_state_after(&settled, |s| s.state_since != settled.state_since);
    assert_eq!(answered.state, STATE_IDLE, "{answered:?}");
    assert_eq!(answered.turn_owed, Some(true), "{answered:?}");
    let fast_frames = fast_watcher.session_history(&session);
    assert!(
        fast_frames.iter().all(|s| s.state != STATE_WORKING),
        "fast run emitted a working frame to the app: {fast_frames:?}"
    );
}

#[test]
fn a_held_verdict_persisted_before_restart_opens_the_turn_once_without_rejudging() {
    let mut w = World::with_fake_terminals();
    let (app, cli) = (w.app(), w.client());
    let cwd = w.path("shop");
    let session = w.spawn(&app, CLAUDE, &cwd, |_| {});
    let terminal = w.fake_terminal(&session);
    let transcript = w.claude_transcript(&cwd, &terminal);
    cli.observe_agent_conversation(&terminal, &transcript);

    let asked = w.wall();
    w.tell_program_status(&terminal, STATE_WORKING, Timestamp::now());
    cli.update_state(&terminal, STATE_WORKING);
    app.await_session(&session, |s| s.state == STATE_WORKING);

    w.elapse(Duration::from_secs(1));
    let replied = w.wall();
    append_turn(
        &transcript.path,
        asked,
        replied,
        "turn-1",
        "Deploy to staging? <!-- attn:state=waiting_input -->",
    );
    w.tell_program_status(&terminal, "done", Timestamp::now());
    cli.update_state(&terminal, STATE_PENDING_APPROVAL);
    app.await_session(&session, |s| s.state == STATE_PENDING_APPROVAL);

    let applied = w.pause_at(CLASSIFIER_VERDICT_APPLIED);
    cli.end_turn(&terminal);
    applied.held().release();
    w.settle();
    assert_eq!(
        queried_session(&cli, &session).state,
        STATE_PENDING_APPROVAL,
        "verdict must stay held behind pending_approval before restart"
    );

    w.kill();
    w.end_hosts();
    w.elapse(Duration::from_secs(5));
    w.start();
    let after = w.app();
    let after_cli = w.client();
    let revived = after.await_session(&session, |s| {
        s.state == STATE_WAITING_INPUT && s.state_reason.as_deref() == Some("classifier_verdict")
    });
    assert_eq!(revived.turn_owed, Some(true), "{revived:?}");
    w.advance(Duration::from_secs(10));
    let log = std::fs::read_to_string(w.data().join("daemon.log")).unwrap();
    let judged_count = log
        .matches("classifySessionState: calling classifier")
        .count();
    assert_eq!(
        judged_count, 1,
        "reply must not be judged again after restart (judged {judged_count} times)"
    );
    assert_eq!(queried_session(&after_cli, &session).turn_owed, Some(true));
    settle_turn(&after, &session);
    after.await_session(&session, |s| {
        s.state == STATE_WAITING_INPUT && !s.turn_owed.unwrap_or(false)
    });
}

#[test]
fn a_seeded_monitor_start_persists_its_merged_runtime_row_on_first_publish() {
    let mut home = World::new(&[]);
    let mut outpost = World::new(&[CLAUDE]);
    let app = home.app();
    let paired = home.pair_outpost(&app, "studio", &outpost);

    let shop = outpost.path("shop");
    let spawned = home.try_spawn(&app, CLAUDE, &shop, |spawn| {
        spawn.host = Some(paired.id.clone());
    });
    assert!(
        spawned.success,
        "spawn claude on outpost: {:?}",
        spawned.error
    );
    let session = spawned.id;
    let run = outpost.next_launched();
    app.type_line(&session, "warmup");
    run.prompted();
    app.await_session(&session, |s| s.state == STATE_WORKING);

    paired.disconnect(&app, &mut outpost);
    outpost.end_hosts();

    let mirror = Connection::open(outpost.data().join("mirror.db")).unwrap();
    let before: Option<String> = mirror
        .query_row(
            "SELECT state FROM session_runtime WHERE session_id = ?1",
            [&session],
            |row| row.get(0),
        )
        .optional()
        .unwrap();
    assert_eq!(before.as_deref(), Some(STATE_WORKING));

    let activating = outpost.pause_at("agent-launch-activating");
    paired.reconnect(&app, &mut outpost);
    let activating = activating.held();

    let stored: Option<String> = mirror
        .query_row(
            "SELECT state FROM session_runtime WHERE session_id = ?1",
            [&session],
            |row| row.get(0),
        )
        .optional()
        .unwrap();
    activating.release();
    assert_eq!(
        stored.as_deref(),
        Some("launching"),
        "seeded monitor start must persist its merged runtime row on first publish"
    );
}

#[test]
fn a_codex_resume_into_a_closed_session_settles_session_start_arriving_before_bind() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    let cwd = w.path("shop");
    w.set_codex_folder_trust(&cwd, "trusted");
    let first = w.spawn(&app, CODEX, &cwd, |_| {});
    let codex = w.launched_in(&app.terminal(&first));
    app.type_line(&first, "find the flaky test");
    codex.prompted();
    codex.reply("It races the tax lookup. <!-- attn:state=idle -->");
    let flaky = codex.conversation_id().to_string();
    app.await_session(&first, |s| s.state == STATE_IDLE);
    cli.unregister(&first);
    app.await_event("session_closed", |m: &SessionClosedMessage| {
        m.session_ledger_entry.id == first
    });

    let fresh = w.spawn(&app, CODEX, &cwd, |_| {});
    let resumed = w.launched_in(&app.terminal(&fresh));
    let move_saved = w.pause_at(CONVERSATION_MOVE_SAVED);
    app.type_line(&fresh, &format!("/resume {flaky}"));
    resumed.prompted();
    let moved = move_saved.held();
    let back = await_successor(&app, &fresh);
    assert_eq!(back.id, first);

    let receipt_awaited = w.pause_at(CONVERSATION_RECEIPT_AWAITED);
    app.type_line(&first, "now fix it");
    receipt_awaited.held().release();
    receipt_awaited.disarm();
    moved.release();
    move_saved.disarm();

    let (got, conversation) = resumed.prompted_conversation();
    assert_eq!(got, "now fix it");
    assert_eq!(conversation, flaky);
    app.await_session(&first, |s| s.state == STATE_WORKING);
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
