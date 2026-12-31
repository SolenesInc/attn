use attn_protocol::{ChatState, Session};
use attn_testworld::{App, Gate, World, queried_session};
use serde_json::Value;

use crate::connections::{OPEN_AI, enable_attnx, idle_attnx_chat};
use crate::returned_words::draft_reads;

fn attnx_chat(w: &mut World) -> (App, Session) {
    let app = enable_attnx(w);
    app.set(OPEN_AI, "sk-attnx");
    let idle = idle_attnx_chat(w, &app);
    (app, idle)
}

fn works_on(app: &App, idle: &Session, words: &str) -> Session {
    app.say_to_chat(idle.id.as_str(), words);
    app.await_state_after(idle, |session| {
        session.state == attn_protocol::SessionState::Working
    })
}

fn rests(app: &App, working: &Session) -> Session {
    app.await_state_after(working, |session| {
        session.state == attn_protocol::SessionState::Idle
    })
}

fn answers(words: &str) -> impl Fn(&Value) -> bool {
    move |row| {
        let text = row["text"].as_str().unwrap_or_default();
        row["_tag"] == "assistant" && text.ends_with(words)
    }
}

fn waiting(chat: &ChatState) -> Vec<&str> {
    let inbox = chat.inbox.iter().flatten();
    inbox.map(|input| &input.text[..]).collect()
}

#[test]
fn a_steer_that_waits_as_an_attnx_run_fails_comes_back_to_the_draft_and_the_next_words_go_alone() {
    let mut w = World::with_attnx_providers();
    let (app, idle) = attnx_chat(&mut w);
    let mut screen = app.watch_chat(idle.id.as_str());
    let gate = Gate::new(&w, "gate");
    let working = works_on(&app, &idle, &gate.failure_words());
    w.await_chat_prompt(&gate.failure_words());
    app.set(OPEN_AI, "sk-new-for-next-run");
    app.say_to_chat(idle.id.as_str(), "and the tests");
    w.await_chat_prompt("and the tests");
    gate.open();
    let end = screen.await_row(|row| row["_tag"] == "end");
    assert_eq!(end["outcome"], "failed", "{end}");
    let failed = rests(&app, &working);
    draft_reads(&app, idle.id.as_str(), "and the tests");
    assert!(waiting(&app.chat_state(idle.id.as_str())).is_empty());

    let working = works_on(&app, &failed, "and the docs");
    let rows = screen.rows_once(answers("you said: and the docs"));
    rests(&app, &working);
    assert!(
        !rows.iter().any(|row| {
            row["text"]
                .as_str()
                .is_some_and(|text| text.contains("and the tests"))
        }),
        "returned steer must not be answered by the next attnx: {rows:?}"
    );
}

#[test]
fn a_message_waits_beside_a_run_whose_agent_cannot_be_ended_and_the_run_still_stops() {
    let mut w = World::with_attnx_providers();
    let (app, idle) = attnx_chat(&mut w);
    let mut screen = app.watch_chat(idle.id.as_str());
    let gate = Gate::new(&w, "gate");
    let working = works_on(&app, &idle, &gate.words());
    w.await_chat_prompt(&gate.words());
    w.settle();

    let hosts = w.refuse_for_chat_hosts();
    app.reload(idle.id.as_str());
    app.say_to_chat(idle.id.as_str(), "and the tests");
    w.settle();
    assert_eq!(
        waiting(&app.chat_state(idle.id.as_str())),
        ["and the tests"]
    );
    let shown = queried_session(&w.client(), idle.id.as_str());
    assert_eq!(
        (&shown.state, &shown.failure),
        (&attn_protocol::SessionState::Working, &None)
    );

    hosts.let_go();
    app.stop_chat(idle.id.as_str());
    draft_reads(&app, idle.id.as_str(), "and the tests");
    let stopped = screen.await_row(|row| row["event"] == "interrupted");
    assert!(stopped["withdrawn"].is_null(), "{stopped}");
    let end = screen.await_row(|row| row["_tag"] == "end");
    assert_eq!(end["outcome"], "interrupted", "{end}");
    assert_eq!(rests(&app, &working).failure, None);
    assert!(waiting(&app.chat_state(idle.id.as_str())).is_empty());
}

#[test]
fn an_attnx_chat_whose_session_is_gone_says_so_and_the_next_words_start_a_new_one() {
    let mut w = World::with_attnx_providers();
    let (app, idle) = attnx_chat(&mut w);
    let mut screen = app.watch_chat(idle.id.as_str());
    let mut last = idle;
    for words in ["hello", "lose", "and now?"] {
        last = rests(&app, &works_on(&app, &last, words));
    }
    screen.await_row(|row| row["event"] == "reset");
    screen.await_row(answers("and now?"));

    let gate = Gate::new(&w, "gate");
    let lost = w.pause_at("attnx-session-lost");
    let working = works_on(&app, &last, &gate.loss_words());
    let lost = lost.held();
    app.say_to_chat(last.id.as_str(), "still there?");
    gate.open();
    w.await_refused_open();
    lost.release();
    rests(&app, &working);
    draft_reads(&app, last.id.as_str(), "still there?");
    assert!(waiting(&app.chat_state(last.id.as_str())).is_empty());
    let next = works_on(&app, &last, "and after that?");
    screen.await_row(answers("you said: and after that?"));
    rests(&app, &next);
    let viewer = w.app();
    let draft = viewer
        .initial
        .drafts
        .iter()
        .flatten()
        .find(|d| d.owner.kind == attn_protocol::DraftKind::Chat && d.owner.id == last.id.as_str())
        .and_then(|d| d.chat.as_ref())
        .and_then(|c| c.markdown.as_deref());
    assert_eq!(draft, Some("still there?"));
}
