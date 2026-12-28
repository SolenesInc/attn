use attn_protocol::go_values::{STATE_IDLE, STATE_WORKING};
use attn_testworld::{PI, World, queried_session};

#[test]
fn a_pi_chat_goes_back_while_pi_rewrites_its_session_map() {
    let mut w = World::new(&[PI]);
    let app = w.app();
    let chat = w.pi_chat(&app);
    app.set("chat_go_back_enabled", "true");
    let mut rested = queried_session(&w.client(), &chat);
    for words in ["first", "second"] {
        app.say_to_chat(&chat, words);
        let working = app.await_state_after(&rested, |s| s.state == STATE_WORKING);
        rested = app.await_state_after(&working, |s| s.state == STATE_IDLE);
    }
    w.settle();
    let first = app.place_in_chat(&chat, "first");

    let map = w.rewrite_pi_sessions();
    app.say_from(&chat, Some(first), "another way");
    map.fill_once_read();
    w.await_chat_prompt("another way");
}
