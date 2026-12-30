use attn_protocol::go_values::STATE_WAITING_INPUT;
use attn_testworld::{CLAUDE, World, await_successor};

const CONVERSATION_DECISION: &str = "conversation-decision";
const SESSION_RESOLVER_PASS: &str = "session-resolver-pass";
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

fn save_the_undecided_conversation(w: &World, terminal: &str) {
    w.client().end_turn(terminal);
}
