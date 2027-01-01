use attn_protocol::{KillSessionMessage, SessionExitedMessage, SessionKind, SessionState};
use attn_testworld::{App, CLAUDE, CODEX, OPENCODE, World, queried_session};
use serde_json::{Value, json};

use super::agent_tools_hints::mcp_initialize;
use super::go_back::says;
use super::returned_words::{details, failed_end};

const ATTN_HEADING: &str = "## Working with attn";

#[test]
fn a_chat_over_acp_that_is_no_bot_reads_changed_instructions_when_a_setting_turns_on_and_off() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    app.set("chat_agents_enabled", "true");
    let chat = w.spawn(&app, CODEX, &w.path("shop"), |m| {
        m.kind = Some(SessionKind::Chat);
        m.initial_prompt = Some("hello".into());
    });
    let (initial, _) = w.next_chat_open();
    assert_eq!(w.await_acp_read("session/prompt").0, "hello");
    await_ends(&app, &chat, 1);
    app.await_session(&chat, |s| s.state == SessionState::Idle);

    app.set("bots_enabled", "true");
    says(&w, &app, &chat, "bots are on");
    let (with_bots, _) = w.next_chat_open();
    assert_ne!(with_bots, initial, "with bots turned on");
    let prompt = w.await_acp_read_nth("session/prompt", 1).0;
    assert_eq!(prompt, format!("{with_bots}bots are on"));

    app.set("bots_enabled", "false");
    says(&w, &app, &chat, "bots are off");
    let (without_bots, _) = w.next_chat_open();
    assert_ne!(without_bots, with_bots, "with bots turned off again");
    let prompt = w.await_acp_read_nth("session/prompt", 2).0;
    assert_eq!(prompt, format!("{without_bots}bots are off"));

    says(&w, &app, &chat, "after nothing");
    assert_eq!(w.await_acp_read_nth("session/prompt", 3).0, "after nothing");
}

#[test]
fn every_claude_chat_keeps_no_system_prompt_and_is_given_the_instructions_of_the_settings_now() {
    let mut w = World::new(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    let chat = w.claude_chat(&app, "");

    says(&w, &app, &chat, "hello");
    let first = w.await_chat_turn("hello");
    assert_eq!(first.snapshot, Some(false), "a plain chat");

    app.set("bots_enabled", "true");
    w.await_no_agents_running();
    says(&w, &app, &chat, "after bots");
    let second = w.await_chat_turn("after bots");
    assert_eq!(second.snapshot, Some(false), "a resumed plain chat");
    assert_ne!(second.instructions, first.instructions);
    assert_eq!(second.prompt, "after bots");

    let made: Value = cli.run("bot new", json!({"name": "Ledger"}));
    let bot = made["session_id"].as_str().unwrap();
    app.await_session(bot, |s| s.state == SessionState::Idle);
    says(&w, &app, bot, "hello bot");
    let turn = w.await_chat_turn("hello bot");
    assert_eq!(turn.snapshot, Some(false), "a bot's chat");
}

#[test]
fn a_branch_of_a_codex_chat_reads_instructions_again_that_stayed_on_the_other() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    says(&w, &app, &chat, "first");
    says(&w, &app, &chat, "second");
    app.set("bots_enabled", "true");
    says(&w, &app, &chat, "third");

    for words in ["another way", "a third way"] {
        let rested = queried_session(&w.client(), &chat);
        app.go_back_in_chat(&chat, "first", words);
        let working = app.await_state_after(&rested, |s| s.state == SessionState::Working);
        app.await_state_after(&working, |s| s.state == SessionState::Idle);
        let read = w.await_chat_prompt(words);
        assert!(
            read.matches(ATTN_HEADING).count() == 1 && read.ends_with(words),
            "with the changed instructions on another branch, Codex read {read:?} for {words:?}"
        );
    }
}

#[test]
fn changed_instructions_that_codex_died_before_reading_go_with_the_next_words_and_only_them() {
    instructions_an_agent_died_before_reading_go_once(CODEX);
}

#[test]
fn changed_instructions_that_opencode_died_before_reading_go_with_the_next_words_and_only_them() {
    instructions_an_agent_died_before_reading_go_once(OPENCODE);
}

fn instructions_an_agent_died_before_reading_go_once(harness: &str) {
    let mut w = World::new(&[harness]);
    let app = w.app();
    let chat = w.chat_on(harness, "", &app);
    let owed = w.pause_every("acp-prompt-owed");
    let say = |words: &str, nth: usize, ends: usize| {
        app.say_to_chat(&chat, words);
        owed.held().release();
        let read = w.await_acp_read_nth("session/prompt", nth).0;
        await_ends(&app, &chat, ends);
        app.await_session(&chat, |s| s.state == SessionState::Idle);
        read
    };
    say("hello", 0, 1);
    app.set("bots_enabled", "true");

    app.say_to_chat(&chat, "are you there?");
    let handing_over = owed.held();
    w.kill_chat_hosts();
    handing_over.release();
    let end = failed_end(&app, &chat);
    assert!(details(&end).contains("before it read"), "{end}");

    let read = say("and now?", 1, 3);
    assert!(
        read.matches(ATTN_HEADING).count() == 1 && read.ends_with("and now?"),
        "after the agent died before it read the changed instructions, the next prompt is {read:?}"
    );
    assert_eq!(say("still there?", 2, 4), "still there?");
}

fn await_ends(app: &App, chat: &str, count: usize) {
    app.watch_chat(chat).await_rows(|rows| {
        let ends = rows
            .iter()
            .filter(|row| row["_tag"] == "turn" || row["_tag"] == "end");
        ends.count() == count
    });
}

#[test]
fn a_codex_conversation_keeps_an_older_intent_map_until_it_compacts() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    let shop = w.path("shop");
    w.set_codex_folder_trust(&shop, "trusted");
    let session = w.spawn(&app, CODEX, &shop, |_| {});
    let codex = w.launched_in(app.terminal(&session).as_str());
    let server = w.codex_server();
    app.type_line(&session, "find the flaky checkout test");
    let (_, conversation) = codex.prompted_conversation();
    codex.reply("It races the tax lookup. Lock it? <!-- attn:state=waiting_input -->");
    app.await_session(&session, |s| {
        s.state == SessionState::WaitingInput && s.turn_owed == Some(true)
    });
    let older = server.developer_texts(&conversation);

    app.set("bots_enabled", "true");
    let kill = KillSessionMessage {
        id: attn_protocol::SessionID::new(&session),
        ..KillSessionMessage::new()
    };
    app.request(&kill, "session_exited", |e: &SessionExitedMessage| {
        e.session_id.as_str() == session
    });
    w.spawn(&app, CODEX, &shop, |m| {
        m.id = attn_protocol::SessionID::new(&session);
        m.resume_session_id = Some(session.clone());
        m.placement = None;
    });
    let codex = w.launched_in(app.terminal(&session).as_str());
    let server = w.latest_codex_server(server);
    app.type_line(&session, "run the tests");
    codex.prompted();
    let after = server.developer_texts(&conversation);
    assert_eq!(
        after, older,
        "a changed setting left the model reading something else"
    );
    codex.reply("Green. <!-- attn:state=idle -->");
    app.await_session(&session, |s| s.state == SessionState::Idle);

    let credential = w.terminal_credential(app.terminal(&session).as_str());
    let current = mcp_initialize(&w.addr(), "/mcp", &credential);
    assert!(current.contains("seed_show"), "{current}");
    let closing: Value = cli.run_as(
        &session,
        "agent close",
        json!({"reason": "done", "self": true, "compact": true}),
    );
    assert_eq!(closing["pending_compact"], true, "{closing}");
    app.await_event::<Value>("session_closed", |e| {
        e["session_ledger_entry"]["id"] == session.as_str()
    });
    server.await_archived(&conversation);
    let resumed = w.spawn(&app, CODEX, &shop, |m| {
        m.resume_session_id = Some(conversation.clone());
    });
    w.launched_in(app.terminal(&resumed).as_str());
    let server = w.latest_codex_server(server);
    let texts = server.developer_texts(&conversation);
    assert_eq!(
        texts.join("\n").matches(&current).count(),
        1,
        "after a compaction the model reads:\n{}",
        texts.join("\n---\n")
    );
}
