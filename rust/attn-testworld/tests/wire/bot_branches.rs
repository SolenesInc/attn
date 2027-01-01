use attn_testworld::{App, CODEX, Client, World, queried_session};
use serde_json::{Value, json};

fn says(app: &App, cli: &Client, chat: &str, words: &str) {
    let rested = queried_session(cli, chat);
    app.say_to_chat(chat, words);
    let working =
        app.await_state_after(&rested, |s| s.state == attn_protocol::SessionState::Working);
    app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);
}

fn goes_back(app: &App, chat: &str) -> [bool; 3] {
    let state = app.chat_state(chat);
    [
        state.place.is_some(),
        state.branches.is_some(),
        state.writesNotes.is_some(),
    ]
}

/// The messages that the chat keeps, on every branch, each with its place and the place it follows.
fn tree(app: &App, chat: &str) -> Vec<(String, i64, i64)> {
    let places = app.places_in_chat(chat).into_iter();
    places.map(|at| (at.said, at.entry, at.after)).collect()
}

pub fn a_bot_and_its_routine(w: &World, app: &App, cli: &Client) -> [String; 2] {
    a_bot_and_its_routine_on(w, app, cli, CODEX)
}

pub fn a_bot_and_its_routine_on(w: &World, app: &App, cli: &Client, harness: &str) -> [String; 2] {
    for setting in ["chat_agents_enabled", "modules_enabled", "bots_enabled"] {
        app.set(setting, "true");
    }
    app.set("new_chat_harness", harness);
    let bot: Value = cli.run("bot new", json!({"name": "Ledger"}));
    let bot_chat = bot["session_id"].as_str().unwrap().to_owned();
    app.await_session(&bot_chat, |s| s.state == attn_protocol::SessionState::Idle);

    let of = json!({"bot": "Ledger", "routine": "Rent check"});
    let _: Value = cli.run(
        "routine new",
        json!({"bot": "Ledger", "name": "Rent check", "prompt": "Check the rent.", "cron": "0 9 * * *"}),
    );
    let _: Value = cli.run("routine run", of.clone());
    w.settle();
    let routine: Value = cli.run("routine show", of);
    let routine_chat = routine["session"].as_str().unwrap().to_owned();
    app.await_session(&routine_chat, |s| {
        s.state == attn_protocol::SessionState::Idle
    });
    [bot_chat, routine_chat]
}

#[test]
fn a_bots_chat_and_its_routines_only_go_on_from_their_end() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    for chat in a_bot_and_its_routine(&w, &app, &cli) {
        says(&app, &cli, &chat, "first");
        says(&app, &cli, &chat, "second");
        assert_eq!(goes_back(&app, &chat), [false; 3], "what {chat} shows");

        let before = tree(&app, &chat);
        let first = app.place_in_chat(&chat, "first");
        for earlier in [0, first] {
            let sent = app.try_say_from(&chat, Some(earlier), "another way");
            assert!(!sent.success, "{chat} went back to {earlier}");
        }
        assert_eq!(tree(&app, &chat), before, "after the refusals");

        says(&app, &cli, &chat, "third");
        let mut after = tree(&app, &chat);
        let (said, _, follows) = after.pop().unwrap();
        assert_eq!(after, before);
        assert_eq!((&*said, follows), ("third", before.last().unwrap().1));
    }

    let other = w.codex_chat(&app);
    assert_eq!(
        goes_back(&app, &other),
        [true; 3],
        "an agent that is no bot"
    );
}
