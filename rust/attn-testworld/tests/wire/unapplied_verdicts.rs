#![expect(
    clippy::disallowed_methods,
    reason = "test code writes transcript fixtures directly"
)]

use std::fs::OpenOptions;
use std::io::Write;
use std::time::Duration;

use attn_protocol::go_values::{STATE_PENDING_APPROVAL, STATE_WAITING_INPUT, STATE_WORKING};
use attn_protocol::{SessionClosedMessage, SessionState};
use attn_testworld::{
    CLAUDE, CODEX, OPENCODE, World, await_successor, queried_session, settle_turn,
};
use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension};
use serde_json::json;

const CONVERSATION_DECISION: &str = "conversation-decision";
const CONVERSATION_MOVE_SAVED: &str = "conversation-move-saved";
const CONVERSATION_RECEIPT_AWAITED: &str = "conversation-receipt-awaited";
const CLASSIFIER_VERDICT_REACHED: &str = "classifier-verdict-reached";
const CLASSIFIER_VERDICT_APPLIED: &str = "classifier-verdict-applied";
const TRANSCRIPT_CATCHING_UP: &str = "transcript-catching-up";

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
    let waits = app.await_session(next.id.as_str(), |s| {
        s.state == attn_protocol::SessionState::WaitingInput
    });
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
    app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::Working
    });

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
        attn_protocol::SessionState::Working,
        "the earlier turn's late verdict answered the next turn's stop before its own verdict arrived"
    );

    second_verdict.release();
    verdicts.disarm();
    app.await_session(&session, |s| s.state == attn_protocol::SessionState::Idle);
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
    app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::Working
    });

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
        attn_protocol::SessionState::Working,
        "the earlier turn's late verdict applied or cleared the next turn's pending classification"
    );

    second_verdict.release();
    verdicts.disarm();
    app.await_session(&session, |s| s.state == attn_protocol::SessionState::Idle);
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
    app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::WaitingInput
    });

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
        attn_protocol::SessionState::Working,
        "OpenCode settled early after an earlier turn's late verdict concluded"
    );

    second_verdict.release();
    verdicts.disarm();
    app.await_session(&session, |s| s.state == attn_protocol::SessionState::Idle);
}

#[test]
fn a_codex_turn_waits_for_its_own_verdict_when_an_earlier_turns_verdict_finishes_late() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    let shop = w.path("shop");
    w.set_codex_folder_trust(&shop, "trusted");
    let session = w.spawn(&app, CODEX, &shop, |_| {});
    let terminal = app.terminal(&session);
    let run = w.launched_in(terminal.as_str());

    app.type_line(&session, "warmup");
    run.prompted();
    run.reply("Warmup? <!-- attn:state=waiting_input -->");
    app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::WaitingInput
    });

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
        attn_protocol::SessionState::Working,
        "Codex settled early after an earlier turn's late verdict concluded"
    );

    second_verdict.release();
    verdicts.disarm();
    app.await_session(&session, |s| s.state == attn_protocol::SessionState::Idle);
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
        app.await_session(&id, |s| s.state == attn_protocol::SessionState::Idle);
        settle_turn(&app, &id);

        w.elapse(Duration::from_secs(2));
        app.type_line(&id, "ask which target to deploy");
        run.prompted();
        cli.update_state(terminal.as_str(), STATE_WAITING_INPUT);
        let mut waiting = app.await_session(&id, |s| {
            s.state == attn_protocol::SessionState::WaitingInput
                && s.state_reason.as_deref() == Some("question_open")
                && s.turn_owed == Some(true)
        });
        if dismissed {
            settle_turn(&app, &id);
            waiting = app.await_session(&id, |s| {
                s.state == attn_protocol::SessionState::WaitingInput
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
            (s.state == attn_protocol::SessionState::WaitingInput
                || s.state == attn_protocol::SessionState::Idle)
                && s.state_updated_at > want.state_updated_at
        });
        let shown = queried_session(&after_cli, id);
        let want_owed = !*dismissed;
        let settled_owed = settled.turn_owed.unwrap_or(false);
        let shown_owed = shown.turn_owed.unwrap_or(false);
        if settled.state != attn_protocol::SessionState::WaitingInput
            || settled.state_since != want.state_since
            || settled_owed != want_owed
            || shown.state != attn_protocol::SessionState::WaitingInput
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
    app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::Working
    });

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
        s.state == attn_protocol::SessionState::Idle
            && s.state_reason.as_deref() == Some("classifier_verdict")
    });
    settle_turn(&app, &session);
    app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::Idle && !s.turn_owed.unwrap_or(false)
    });

    w.elapse(Duration::from_secs(5));
    cli.update_state(&terminal, STATE_PENDING_APPROVAL);
    app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::PendingApproval
    });

    w.elapse(Duration::from_secs(5));
    w.tell_program_status(&terminal, "done", Timestamp::now());
    let second = app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::Idle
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
    let working = app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::Working
    });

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

    let settled = app.await_state_after(&working, |s| {
        s.state != attn_protocol::SessionState::Working
    });
    assert_eq!(
        settled.state,
        attn_protocol::SessionState::WaitingInput,
        "verdict that arrived during idle compaction was dropped: state={}, reason={:?}",
        settled.state,
        settled.state_reason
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
    app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::Working
    });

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
        s.state == attn_protocol::SessionState::WaitingInput
            && s.state_reason.as_deref() == Some("classifier_verdict")
    });

    w.elapse(Duration::from_secs(2));
    w.tell_program_status(&terminal, STATE_WORKING, Timestamp::now());
    let working = app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::Working
            && s.state_updated_at > waiting.state_updated_at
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
        (s.state == attn_protocol::SessionState::Idle
            || s.state == attn_protocol::SessionState::WaitingInput)
            && s.state_updated_at > working.state_updated_at
    });
    let shown = queried_session(&after_cli, &session);
    assert_eq!(
        settled.state,
        attn_protocol::SessionState::Idle,
        "superseded waiting verdict came back after restarting while working: settled=(state={}, reason={:?}) shown=(state={}, reason={:?})",
        settled.state,
        settled.state_reason,
        shown.state,
        shown.state_reason
    );
    assert_eq!(shown.state, attn_protocol::SessionState::Idle, "{shown:?}");
    assert_ne!(
        shown.state_reason.as_deref(),
        Some("classifier_verdict"),
        "{shown:?}"
    );
}

#[test]
fn a_stop_with_background_work_emits_no_spurious_intermediate_states() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let session = w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let run = w.launched(&session);
    app.await_session(&session, |s| s.state == attn_protocol::SessionState::Idle);
    settle_turn(&app, &session);
    app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::Idle && !s.turn_owed.unwrap_or(false)
    });

    app.type_line(&session, "start the watcher");
    run.prompted();
    app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::Working
    });

    let bg_watcher = w.app();
    let applied = w.pause_at(CLASSIFIER_VERDICT_APPLIED);
    run.reply_leaving_background_work("Watcher running in background.", "watch tests");
    applied.held().release();
    let parked = bg_watcher.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::Working
            && s.state_reason.as_deref() == Some("background_work")
    });
    assert_ne!(parked.turn_owed, Some(true), "{parked:?}");
    let bg_frames = bg_watcher.session_history(&session);
    assert!(
        bg_frames
            .iter()
            .all(|s| s.state == attn_protocol::SessionState::Working && s.turn_owed != Some(true)),
        "stop with background work emitted a spurious intermediate frame: {bg_frames:?}"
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
    app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::Working
    });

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
    app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::PendingApproval
    });

    let applied = w.pause_at(CLASSIFIER_VERDICT_APPLIED);
    cli.end_turn(&terminal);
    applied.held().release();
    w.settle();
    assert_eq!(
        queried_session(&cli, &session).state,
        attn_protocol::SessionState::PendingApproval,
        "verdict must stay held behind pending_approval before restart"
    );

    w.kill();
    let daemon_log = w.data().join("daemon.log");
    let logged_before_restart = std::fs::read_to_string(&daemon_log).unwrap().len();
    w.end_hosts();
    w.elapse(Duration::from_secs(5));
    w.start();
    let after = w.app();
    let after_cli = w.client();
    let revived = after.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::WaitingInput
            && s.state_reason.as_deref() == Some("classifier_verdict")
    });
    assert_eq!(revived.turn_owed, Some(true), "{revived:?}");
    w.advance(Duration::from_secs(10));
    let log = std::fs::read_to_string(&daemon_log).unwrap();
    let logged_since_restart = &log[logged_before_restart..];
    assert!(
        !logged_since_restart.contains("classifySessionState: calling classifier"),
        "reply must not be judged again after restart"
    );
    assert_eq!(queried_session(&after_cli, &session).turn_owed, Some(true));
    settle_turn(&after, &session);
    after.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::WaitingInput && !s.turn_owed.unwrap_or(false)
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
    app.type_line(session.as_str(), "warmup");
    run.prompted();
    app.await_session(session.as_str(), |s| {
        s.state == attn_protocol::SessionState::Working
    });

    paired.disconnect(&app, &mut outpost);
    outpost.end_hosts();

    let mirror = Connection::open(outpost.data().join("mirror.db")).unwrap();
    let before: Option<String> = mirror
        .query_row(
            "SELECT state FROM session_runtime WHERE session_id = ?1",
            [session.as_str()],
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
            [session.as_str()],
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
    let codex = w.launched_in(app.terminal(&first).as_str());
    app.type_line(&first, "find the flaky test");
    codex.prompted();
    codex.reply("It races the tax lookup. <!-- attn:state=idle -->");
    let flaky = codex.conversation_id().to_string();
    app.await_session(&first, |s| s.state == attn_protocol::SessionState::Idle);
    cli.unregister(&first);
    app.await_event("session_closed", |m: &SessionClosedMessage| {
        m.session_ledger_entry.id.as_str() == first
    });

    let fresh = w.spawn(&app, CODEX, &cwd, |_| {});
    let resumed = w.launched_in(app.terminal(&fresh).as_str());
    let move_saved = w.pause_at(CONVERSATION_MOVE_SAVED);
    app.type_line(&fresh, &format!("/resume {flaky}"));
    resumed.prompted();
    let moved = move_saved.held();
    let back = await_successor(&app, &fresh);
    assert_eq!(back.id.as_str(), first);

    let receipt_awaited = w.pause_at(CONVERSATION_RECEIPT_AWAITED);
    app.type_line(&first, "now fix it");
    receipt_awaited.held().release();
    receipt_awaited.disarm();
    moved.release();
    move_saved.disarm();

    let (got, conversation) = resumed.prompted_conversation();
    assert_eq!(got, "now fix it");
    assert_eq!(conversation, flaky);
    app.await_session(&first, |s| s.state == attn_protocol::SessionState::Working);
}

#[test]
fn an_unbound_claude_settled_reply_is_judged_after_restart_while_still_unbound() {
    assert_unbound_reply_judged_after_restart(CLAUDE, "/clear", false);
}

#[test]
fn an_unbound_claude_mid_reply_crash_settles_and_judges_after_restart_while_still_unbound() {
    assert_unbound_reply_judged_after_restart(CLAUDE, "/clear", true);
}

#[test]
fn an_unbound_codex_settled_reply_is_judged_after_restart_while_still_unbound() {
    assert_unbound_reply_judged_after_restart(CODEX, "/new", false);
}

#[test]
fn an_unbound_codex_mid_reply_crash_settles_and_judges_after_restart_while_still_unbound() {
    assert_unbound_reply_judged_after_restart(CODEX, "/new", true);
}

fn assert_unbound_reply_judged_after_restart(
    harness: &str,
    move_command: &str,
    mid_reply_crash: bool,
) {
    let mut w = World::new(&[harness]);
    let app = w.app();
    let shop = w.path("shop");
    if harness == CODEX {
        w.set_codex_folder_trust(&shop, "trusted");
    }
    let first = w.spawn(&app, harness, &shop, |_| {});
    let terminal = app.terminal(&first);
    let run = w.launched_in(terminal.as_str());
    let codex_server = (harness == CODEX).then(|| w.codex_server());

    app.type_line(&first, "add a discount field");
    run.prompted();
    run.reply("The field is in. <!-- attn:state=waiting_input -->");
    app.await_session(&first, |s| s.turn_owed == Some(true));

    let decision = w.pause_at(CONVERSATION_DECISION);
    app.type_line(&first, move_command);
    run.prompted();
    let _undecided = decision.held();

    app.type_line(&first, "fix the cart total");
    let (_, new_conversation) = run.prompted_conversation();

    if mid_reply_crash {
        w.kill();
        if let Some(server) = codex_server {
            server.reply_thread_unheard(
                &new_conversation,
                "With or without tax? <!-- attn:state=waiting_input -->",
            );
        } else {
            run.reply("With or without tax? <!-- attn:state=waiting_input -->");
        }
    } else {
        let reached = w.pause_at(CLASSIFIER_VERDICT_REACHED);
        run.reply("With or without tax? <!-- attn:state=waiting_input -->");
        let _verdict = reached.held();
        w.kill();
        reached.disarm();
    }

    w.elapse(Duration::from_secs(60));
    let applied = w.pause_at(CLASSIFIER_VERDICT_APPLIED);
    w.start();
    let after = w.app();
    let still_undecided = decision.held();

    let armings = w.clock_armings();
    w.elapse(Duration::from_millis(600));
    w.await_timer_since("transcript-poll", armings);
    w.elapse(Duration::from_secs(2));

    applied.held().release();
    still_undecided.release();

    let next = await_successor(&after, &first);
    let waits = after.await_session(next.id.as_str(), |s| {
        s.state == attn_protocol::SessionState::WaitingInput && s.turn_owed == Some(true)
    });
    assert_eq!(
        waits.state,
        attn_protocol::SessionState::WaitingInput,
        "{waits:?}"
    );
    assert_eq!(waits.turn_owed, Some(true), "{waits:?}");
}

fn turn_opened_events(db: &std::path::Path, session: &str) -> Vec<serde_json::Value> {
    let conn = Connection::open(db).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT payload FROM bus_events WHERE name = 'session.state.changed' AND subject = ?1",
        )
        .unwrap();
    let rows = stmt
        .query_map([session], |row| row.get::<_, String>(0))
        .unwrap();
    let mut found = Vec::new();
    for payload in rows {
        let value: serde_json::Value = serde_json::from_str(&payload.unwrap()).unwrap();
        let core = &value["core"];
        if core["state"] == STATE_WAITING_INPUT && !core["turn"]["opened_at"].is_null() {
            found.push(value);
        }
    }
    found
}

#[test]
fn an_unbound_pending_approval_survives_restart() {
    let mut w = World::with_fake_terminals();
    let (app, cli) = (w.app(), w.client());
    let cwd = w.path("shop");
    let first = w.spawn(&app, CLAUDE, &cwd, |_| {});
    let terminal = w.fake_terminal(&first);
    let transcript1 = w.claude_transcript(&cwd, &terminal);
    cli.observe_agent_conversation(&terminal, &transcript1);

    let decision = w.pause_at(CONVERSATION_DECISION);
    let transcript2 = w.claude_transcript(&cwd, "approval-conv");
    cli.observe_agent_conversation(&terminal, &transcript2);
    let _undecided = decision.held();

    cli.update_state(&terminal, STATE_WORKING);
    cli.update_state(&terminal, STATE_PENDING_APPROVAL);

    w.kill();
    w.elapse(Duration::from_secs(5));
    w.start();
    let after = w.app();
    let still_undecided = decision.held();
    still_undecided.release();

    let next = await_successor(&after, &first);
    let shown = after.await_session(next.id.as_str(), |s| {
        s.state == attn_protocol::SessionState::PendingApproval
    });
    assert_eq!(
        shown.state,
        attn_protocol::SessionState::PendingApproval,
        "{shown:?}"
    );
}

#[test]
fn an_unbound_waiting_question_survives_restart_with_one_turn() {
    let mut w = World::with_fake_terminals();
    let (app, cli) = (w.app(), w.client());
    let cwd = w.path("shop");
    let first = w.spawn(&app, CLAUDE, &cwd, |_| {});
    let terminal = w.fake_terminal(&first);
    let transcript1 = w.claude_transcript(&cwd, &terminal);
    cli.observe_agent_conversation(&terminal, &transcript1);

    let decision = w.pause_at(CONVERSATION_DECISION);
    let transcript2 = w.claude_transcript(&cwd, "question-conv");
    cli.observe_agent_conversation(&terminal, &transcript2);
    let _undecided = decision.held();

    cli.update_state(&terminal, STATE_WORKING);
    cli.update_state(&terminal, STATE_WAITING_INPUT);

    w.kill();
    w.elapse(Duration::from_secs(5));
    w.start();
    let after = w.app();
    let still_undecided = decision.held();
    still_undecided.release();

    let next = await_successor(&after, &first);
    let shown = after.await_session(next.id.as_str(), |s| {
        s.state == attn_protocol::SessionState::WaitingInput && s.turn_owed == Some(true)
    });
    assert_eq!(
        shown.state,
        attn_protocol::SessionState::WaitingInput,
        "{shown:?}"
    );
    assert_eq!(shown.turn_owed, Some(true), "{shown:?}");
    let events = turn_opened_events(&w.data().join("home.db"), next.id.as_str());
    assert_eq!(events.len(), 1, "{events:#?}");
}

#[test]
fn a_working_bound_session_interrupted_while_down_comes_back_idle_after_restart() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let shop = w.path("shop");
    let first = w.spawn(&app, CLAUDE, &shop, |_| {});
    let run = w.launched(&first);
    app.await_session(&first, |s| s.state == attn_protocol::SessionState::Idle);
    settle_turn(&app, &first);
    app.await_session(&first, |s| {
        s.state == attn_protocol::SessionState::Idle && !s.turn_owed.unwrap_or(false)
    });

    app.type_line(&first, "add a discount field");
    run.prompted();
    app.await_session(&first, |s| s.state == attn_protocol::SessionState::Working);

    w.kill();
    run.halt();
    w.elapse(Duration::from_secs(60));
    let catching_up = w.pause_at(TRANSCRIPT_CATCHING_UP);
    w.start();
    let unread = catching_up.held();
    let after = w.app();
    unread.release();

    let settled = after.await_session(&first, |s| s.state == attn_protocol::SessionState::Idle);
    assert_eq!(
        settled.state,
        attn_protocol::SessionState::Idle,
        "{settled:?}"
    );
    assert_eq!(
        settled.state_reason.as_deref(),
        Some("turn_aborted"),
        "{settled:?}"
    );
}

#[test]
fn an_agent_that_moved_on_while_the_daemon_was_down_comes_back_as_it_now_is() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let agents = ["finished", "answered", "declined", "asking"].map(|name| {
        let session = w.spawn(&app, CLAUDE, &w.path(name), |_| {});
        let run = w.launched(&session);
        app.type_line(&session, "add a discount field");
        run.prompted();
        app.await_session(&session, |s| s.state == SessionState::Working);
        (session, run)
    });
    let [
        (finished, finished_run),
        (answered, answered_run),
        (declined, declined_run),
        (asking, _),
    ] = &agents;
    for session in [answered, declined, asking] {
        w.client()
            .ask_approval(app.terminal(session).as_str(), "Allow edit?");
        app.await_session(session, |s| s.state == SessionState::PendingApproval);
    }

    w.stop();
    w.elapse(Duration::from_secs(5));
    finished_run.reply_unheard("Added the discount field. <!-- attn:state=idle -->");
    answered_run.reply_unheard("Edited it. <!-- attn:state=idle -->");
    declined_run.halt();
    let catching_up = w.pause_every(TRANSCRIPT_CATCHING_UP);
    w.start();
    let unread = agents.each_ref().map(|_| catching_up.held());
    let after = w.app();

    for (session, _) in &agents {
        let mut shown = after.initial.sessions.iter().flatten();
        let came = shown
            .find(|s| s.id.as_str() == session)
            .expect("the session");
        let expected = match session == asking {
            true => SessionState::PendingApproval,
            false => SessionState::Working,
        };
        assert_eq!(came.state, expected, "{came:?}");
    }
    drop(unread);
    for session in [finished, answered] {
        after.await_session(session, |s| s.state == SessionState::Idle);
    }
    let settled = after.await_session(declined, |s| s.state == SessionState::Idle);
    assert_eq!(
        settled.state_reason.as_deref(),
        Some("turn_aborted"),
        "{settled:?}"
    );
    w.settle();
    let asks = queried_session(&w.client(), asking);
    assert_eq!(asks.state, SessionState::PendingApproval, "{asks:?}");
}

#[test]
fn an_unbound_claude_reply_written_before_restart_counts_its_tokens_once_after_bind() {
    assert_unbound_reply_before_restart_counts_tokens_once(CLAUDE, "/clear");
}

#[test]
fn an_unbound_codex_reply_written_before_restart_counts_its_tokens_once_after_bind() {
    assert_unbound_reply_before_restart_counts_tokens_once(CODEX, "/new");
}

fn assert_unbound_reply_before_restart_counts_tokens_once(harness: &str, move_command: &str) {
    let mut w = World::new(&[harness]);
    let app = w.app();
    let shop = w.path("shop");
    if harness == CODEX {
        w.set_codex_folder_trust(&shop, "trusted");
    }
    let first = w.spawn(&app, harness, &shop, |_| {});
    let terminal = app.terminal(&first);
    let run = w.launched_in(terminal.as_str());

    app.type_line(&first, "add a discount field");
    run.prompted();
    let initial = "The field is in. <!-- attn:state=waiting_input -->";
    run.reply(initial);
    let initial_tokens = 2 * initial.len() as i64;
    app.await_session(&first, |s| {
        s.usage
            .as_ref()
            .is_some_and(|u| u.total_tokens == initial_tokens)
    });

    let decision = w.pause_at(CONVERSATION_DECISION);
    app.type_line(&first, move_command);
    run.prompted();
    let _undecided = decision.held();

    app.type_line(&first, "fix the cart total");
    run.prompted();
    let before_restart = "With or without tax? <!-- attn:state=waiting_input -->";
    let reached = w.pause_at(CLASSIFIER_VERDICT_REACHED);
    run.reply(before_restart);
    let _verdict = reached.held();
    w.kill();
    reached.disarm();

    w.elapse(Duration::from_secs(60));
    let applied = w.pause_at(CLASSIFIER_VERDICT_APPLIED);
    w.start();
    let after = w.app();
    let still_undecided = decision.held();

    let armings = w.clock_armings();
    w.elapse(Duration::from_millis(600));
    w.await_timer_since("transcript-poll", armings);
    w.elapse(Duration::from_secs(2));

    applied.held().release();
    still_undecided.release();

    let next = await_successor(&after, &first);
    let before_tokens = 2 * before_restart.len() as i64;
    let bound = after.await_session(next.id.as_str(), |s| {
        s.usage
            .as_ref()
            .is_some_and(|u| u.total_tokens == before_tokens)
    });
    assert_eq!(
        bound.usage.as_ref().and_then(|u| u.measurement_incomplete),
        None,
        "{bound:?}"
    );

    let after_bind = "With tax applied. <!-- attn:state=idle -->";
    after.type_line(next.id.as_str(), "with tax");
    run.prompted();
    run.reply(after_bind);
    let after_tokens = before_tokens + 2 * after_bind.len() as i64;
    let settled = after.await_session(next.id.as_str(), |s| {
        s.usage
            .as_ref()
            .is_some_and(|u| u.total_tokens == after_tokens)
    });
    assert_eq!(
        settled
            .usage
            .as_ref()
            .and_then(|u| u.measurement_incomplete),
        None,
        "{settled:?}"
    );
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
