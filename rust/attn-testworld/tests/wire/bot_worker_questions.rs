use std::time::Duration;

use attn_protocol::AgentInboxBatchResult;
use attn_protocol::go_values::STATE_WAITING_INPUT;
use attn_testworld::{CLAUDE, CODEX, World};
use serde_json::json;

use crate::bot_branches::a_bot_and_its_routine;

const STOP_WAIT: Duration = Duration::from_mins(15);

#[test]
fn a_bot_is_told_that_its_worker_ended_its_turn_with_a_question_and_no_ask() {
    let mut w = World::with_model_calls(&[CLAUDE, CODEX]);
    let (app, cli) = (w.app(), w.client());
    let [bot, _] = a_bot_and_its_routine(&w, &app, &cli);
    w.model_answers(
        "Classify how the agent's turn ended",
        r#"{"verdict":"WAITING"}"#,
    );
    w.model_answers(
        "Decide whether this agent's turn should open to the user now.",
        r#"{"verdict":"OPEN","label":"asks you","reason":"it asks which column comes first"}"#,
    );
    let task = "Migrate the first table";
    let worker = cli.delegate(&bot, CLAUDE, "terminal", &w.path("shop"), task);
    let run = w.next_launched();
    run.prompted();
    run.reply("Which column comes first?");
    let asks = app.await_session(&worker.session_id, |s| s.state == STATE_WAITING_INPUT);
    assert_ne!(
        asks.turn_owed,
        Some(true),
        "the user owes a bot's worker nothing"
    );

    w.advance(STOP_WAIT);
    w.await_chat_prompt("<attn-note kind=\"inbox\">");
    let read: AgentInboxBatchResult = cli.run_in(&bot, "agent inbox", json!({}));
    let told: Vec<&str> = read.items.iter().map(|item| &*item.content).collect();
    assert_eq!(told.len(), 1, "the bot reads {told:?}");
    for says in [task, "it asks which column comes first"] {
        assert!(told[0].contains(says), "the bot reads {told:?}");
    }
}
