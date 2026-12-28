use attn_protocol::Session;
use attn_protocol::go_values::{STATE_IDLE, STATE_WORKING};
use attn_testworld::{App, CODEX, OPENCODE, PI, World, queried_session};

const RESTARTS_THAT_GIVE_A_TASK_UP: usize = 5;

fn rests(session: &Session) -> bool {
    session.state == STATE_IDLE
}

pub fn says(w: &World, app: &App, chat: &str, words: &str) {
    let rested = queried_session(&w.client(), chat);
    app.say_to_chat(chat, words);
    let working = app.await_state_after(&rested, |session| session.state == STATE_WORKING);
    app.await_state_after(&working, rests);
}

fn chat_that_talked(w: &mut World, harness: &str) -> String {
    let app = w.app();
    let chat = w.chat_on(harness, "", &app);
    app.set("chat_go_back_enabled", "true");
    says(w, &app, &chat, "first");
    says(w, &app, &chat, "second");
    chat
}

#[test]
fn a_go_back_that_a_restart_cuts_off_goes_on_without_another_copy_of_the_session() {
    let mut w = World::new(&[OPENCODE]);
    let chat = chat_that_talked(&mut w, OPENCODE);
    w.restart_crashing_at("chat-going-back");
    let app = w.app();
    app.go_back_in_chat(&chat, "first", "another way");
    w.await_crash();
    w.start();
    let app = w.app();
    assert_eq!(
        app.await_chat_row(&chat, "assistant: you said: another way"),
        [
            "user: first",
            "assistant: you said: first",
            "user: another way",
            "assistant: you said: another way"
        ]
    );
    let sessions = w.agent_sessions_with("you said: first");
    assert_eq!(sessions, 2, "the session and one copy of it");
}

const TALKED: [&str; 4] = [
    "user: first",
    "assistant: you said: first",
    "user: second",
    "assistant: you said: second",
];

/// Every daemon dies as the chat goes on from its first message, until the go-back is given up.
fn give_up_going_back(w: &mut World, chat: &str) -> App {
    w.restart_crashing_at("chat-going-back");
    w.app().go_back_in_chat(chat, "first", "another way");
    w.await_crash();
    for _ in 1..RESTARTS_THAT_GIVE_A_TASK_UP {
        w.start_crashing_at("chat-going-back");
        w.await_crash();
    }
    w.start();
    let app = w.app();
    let why = "notice: The chat did not go on from there: ";
    let shown = app.await_chat_row(chat, why);
    let (stayed, before) = shown.split_last().unwrap();
    assert_eq!(before, TALKED);
    assert!(
        stayed.starts_with(why) && stayed.ends_with("[another way]"),
        "{stayed}"
    );
    app
}

#[test]
fn a_codex_whose_session_may_be_cut_reads_the_chat_again_in_a_new_one() {
    let mut w = World::new(&[CODEX]);
    let chat = chat_that_talked(&mut w, CODEX);
    let app = give_up_going_back(&mut w, &chat);
    says(&w, &app, &chat, "go on");
    let read = w.last_chat_prompt();
    assert!(read.remembers.is_empty(), "{read:?}");
    let told = read.text.matches("you said: second").count();
    assert!(told == 1 && read.text.ends_with("go on"), "{read:?}");
}

#[test]
fn a_pi_whose_session_was_cut_has_all_its_turns_again_before_it_goes_on() {
    let mut w = World::new(&[PI]);
    let chat = chat_that_talked(&mut w, PI);
    let before = w.last_chat_prompt();
    give_up_going_back(&mut w, &chat);

    w.restart_crashing_at("chat-coming-back");
    let app = w.app();
    app.send_to_chat(&chat, "go on");
    w.await_crash();
    assert_eq!(w.last_chat_prompt().text, before.text, "no agent ran yet");
    w.start();
    w.await_chat_prompt("go on");
    let read = w.last_chat_prompt();
    assert_eq!(read.text, "go on");
    assert_eq!(read.remembers, TALKED);
}

#[test]
fn a_pi_whose_session_was_cut_has_all_its_turns_again_after_the_chat_was_with_another() {
    let mut w = World::new(&[PI, OPENCODE]);
    let chat = chat_that_talked(&mut w, PI);
    give_up_going_back(&mut w, &chat);
    w.restart_crashing_at("chat-switch-leaving");
    w.app().send_harness_pick(&chat, OPENCODE);
    w.await_crash();
    w.start();
    let app = w.app();
    app.await_shown(&chat, |session| session.agent == OPENCODE);
    app.pick_harness(&chat, PI);
    w.app().await_shown(&chat, |session| session.agent == PI);
    says(&w, &app, &chat, "go on");
    assert_eq!(w.last_chat_prompt().remembers, TALKED);
}
