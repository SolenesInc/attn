use super::*;

const END: &str = "tile.c.chat.failed.end";
const LATER: &str = "2023-11-14T22:13:20.124Z";

fn at(model: &str) -> Value {
    let mut state = idle();
    state["model"] = json!({"harness":"attnx", "model":model});
    state
}

fn failed(kind: &str, model: &str) -> Value {
    json!([
        {"_tag":"user", "id":"u", "entry":1, "text":"Add a test for it"},
        {"_tag":"end", "id":"end", "entry":2, "outcome":"failed", "harness":"attnx", "at":1700000000123_i64,
         "failure":{"kind":kind, "model":model, "details":"HTTP 400", "text":"Failure", "steps":[]}}
    ])
}

fn stopped_on(daemon: Daemon, kind: &str, model: &str) -> World {
    daemon.on("chat_continue", |_| talked());
    let session = Session {
        agent: "attnx".into(),
        failure: Some(kind.into()),
        ..chat_session(None)
    };
    let mut world = start_as(daemon, session);
    emit(
        &mut world,
        1,
        true,
        timeline(failed(kind, model), at(model)),
    );
    world
}

fn title(world: &World) -> String {
    named(world, &format!("{END}.title")).unwrap_or_default()
}

fn since(daemon: &Daemon, id: &str, timestamp: Option<&str>) {
    let mut account = provider(["ChatGPT (API)", "Anthropic key", "OpenCode Go"]);
    let c = account
        .connections
        .iter_mut()
        .flatten()
        .find(|c| c.id == id)
        .unwrap();
    c.since = timestamp.map(str::to_owned);
    daemon.on("chat_providers", move |r| {
        listed_at(r["host"].as_str().unwrap_or_default(), account.clone())
    });
}

#[test]
fn a_refused_key_needs_a_later_acceptance_on_the_connection_that_failed() {
    let daemon = attnx();
    offers(&daemon, FIRST_MODELS);
    let mut world = stopped_on(daemon, "key_refused", "anthropic/claude");
    for (provider, when) in [
        ("openai", LATER),
        ("anthropic", "2023-11-14T22:13:20.122Z"),
        ("anthropic", "2023-11-14T22:13:20.123Z"),
    ] {
        since(&world.daemon, provider, Some(when));
        changed(&mut world);
        assert_eq!(title(&world), "Your API key was rejected");
        assert!(shows(&world, &format!("{END}.replace_key")));
        assert!(!shows(&world, &format!("{END}.retry")));
    }
    since(&world.daemon, "anthropic", Some(LATER));
    changed(&mut world);
    assert_eq!(title(&world), "Your new API key was accepted");
    assert!(!shows(&world, &format!("{END}.replace_key")));
    press_chord(&mut world, "mod+enter");
    assert_eq!(sent(&world, "chat_continue").len(), 1);
    assert!(sent(&world, "chat_send").is_empty());
    let mut again = failed("key_refused", "anthropic/claude");
    again[1]["at"] = json!(1700000000125_i64);
    again[1]["id"] = json!("again");
    emit(&mut world, 2, true, timeline(again, at("anthropic/claude")));
    assert!(shows(&world, "tile.c.chat.failed.again.replace_key"));
    assert!(!shows(&world, "tile.c.chat.failed.again.retry"));
}

#[test]
fn after_a_restart_an_unknown_key_time_opens_the_replacement_field_without_sending() {
    let daemon = attnx();
    offers(&daemon, FIRST_MODELS);
    since(&daemon, "anthropic", Some(LATER));
    let mut world = stopped_on(daemon, "key_refused", "anthropic/claude");
    assert_eq!(title(&world), "Your new API key was accepted");
    since(&world.daemon, "anthropic", None);
    world.reconnect();
    world.settle();
    assert_eq!(title(&world), "Your API key was rejected");
    assert!(shows(&world, &format!("{END}.choose_model")));
    press_chord(&mut world, "mod+enter");
    assert_eq!(pane(&world, "name"), "Anthropic");
    assert_eq!(focused(&world).as_deref(), Some(FIELD));
    paste(&mut world, "sk-ant-made-up");
    world.daemon.on("set_setting", |_| {
        check(true, "Anthropic accepted the key.")
    });
    since(&world.daemon, "anthropic", Some(LATER));
    press(&mut world, Key::Enter);
    assert_eq!(
        sets(&world),
        [(json!("attnx.anthropic_key"), json!("sk-ant-made-up"))]
    );
    assert!(!shows(&world, FILTER));
    assert_eq!(title(&world), "Your new API key was accepted");
    assert!(sent(&world, "chat_continue").is_empty());
    assert!(sent(&world, "chat_send").is_empty());
}

#[test]
fn connect_and_replace_key_open_the_failed_provider_even_when_its_model_vanished() {
    for (kind, state, model, name) in [
        ("signed_out", "none", "opencode-go/old", "OpenCode Go"),
        ("key_refused", "refused", "opencode/old", "OpenCode"),
    ] {
        let daemon = attnx();
        connected(&daemon, FIRST_MODELS, ["ChatGPT", "Anthropic key", state]);
        let mut world = stopped_on(daemon, kind, model);
        press_chord(&mut world, "mod+enter");
        assert_eq!(pane(&world, "name"), name, "{kind}");
        assert_eq!(focused(&world).as_deref(), Some(FIELD));
        assert!(sent(&world, "chat_continue").is_empty());
        assert!(models_picked(&world).is_empty());
    }
}

#[test]
fn a_key_without_go_is_not_a_rejected_key() {
    let daemon = attnx();
    connected(
        &daemon,
        FIRST_MODELS,
        ["ChatGPT", "Anthropic key", "OpenCode"],
    );
    let mut world = stopped_on(daemon, "key_refused", "opencode-go/glm");
    assert_eq!(title(&world), "This model is not available");
    assert!(!shows(&world, &format!("{END}.replace_key")));
    assert!(!shows(&world, &format!("{END}.dismiss")));
    press_chord(&mut world, "mod+enter");
    assert!(shows(&world, FILTER));
    assert!(sent(&world, "chat_continue").is_empty());
}

#[test]
fn a_new_model_shows_its_own_payer_until_the_failed_run_is_answered() {
    let daemon = attnx();
    offers(&daemon, FIRST_MODELS);
    let mut world = stopped_on(daemon, "no_credit", "anthropic/claude");
    let mut rows = failed("no_credit", "anthropic/claude");
    rows.as_array_mut().unwrap().push(json!({"_tag":"notice", "id":"n", "entry":3, "event":"model", "text":"Now on another model"}));
    for (i, model, price) in [
        (2, "opencode-go/glm", "OpenCode Go"),
        (3, "opencode/glm", "OpenCode · $1.40 / $4.40 per million"),
    ] {
        emit(&mut world, i, true, timeline(rows.clone(), at(model)));
        assert_eq!(title(&world), "Model glm answers next");
        assert_eq!(
            named(&world, &format!("{END}.note")).as_deref(),
            Some(price)
        );
        assert!(shows(&world, &format!("{END}.send")));
        assert!(shows(&world, &format!("{END}.choose_model")));
    }
    click(&mut world, COMPOSER);
    world.gesture(|app| app.type_text("Not for that run"));
    world.settle();
    press_chord(&mut world, "mod+enter");
    assert_eq!(sent(&world, "chat_continue").len(), 1);
    assert!(sent(&world, "chat_send").is_empty());
    assert_eq!(composed(&world), "Not for that run");
    rows.as_array_mut().unwrap().extend([
        json!({"_tag":"assistant", "id":"a", "entry":4, "text":"Here it is"}),
        json!({"_tag":"turn", "id":"t", "entry":5}),
    ]);
    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            agent: "attnx".into(),
            ..chat_session(None)
        },
        ..SessionStateChangedMessage::new()
    });
    emit(&mut world, 4, true, timeline(rows, at("opencode/glm")));
    assert_eq!(title(&world), "Account is out of credit");
    for button in ["send", "choose_model", "retry"] {
        assert!(!shows(&world, &format!("{END}.{button}")));
    }
}

const DISMISS: &str = "tile.c.chat.failure.dismiss";
const GO: &str = "opencode-go/glm";
const BALANCE: &str = "opencode/glm";

fn interrupted_on(model: &str) -> World {
    let mut world = limited(model, 600);
    world.daemon.on("chat_continue", |_| talked());
    let rows = json!([
        {"_tag":"user", "id":"u", "entry":1, "text":"Check the totals"},
        {"_tag":"end", "id":"end", "entry":2, "outcome":"interrupted"}
    ]);
    emit(&mut world, 2, true, timeline(rows, at(model)));
    world
}

#[test]
fn a_stopped_run_at_the_go_limit_needs_a_choice_instead_of_continue_until_reset() {
    use std::time::Duration;
    let mut world = interrupted_on(GO);
    click(&mut world, COMPOSER);
    world.gesture(|app| app.type_text("A separate question"));
    world.settle();
    press_chord(&mut world, "mod+enter");
    assert!(sent(&world, "chat_continue").is_empty());
    assert!(shows(&world, FILTER));
    press(&mut world, Key::Escape);
    assert!(!shows(&world, "tile.c.chat.continue"));
    assert!(shows(&world, "tile.c.chat.failure.choose_model"));
    let note = named(&world, "tile.c.chat.failure.note").unwrap();
    assert!(note.starts_with("If Use balance is on in OpenCode Console"));
    draft_saves(&mut world);
    assert!(world.runtime_rests_for(Duration::from_secs(599)));
    world.advance(Duration::from_secs(600));
    assert!(!shows(&world, DISMISS));
    assert!(shows(&world, "tile.c.chat.continue"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn closing_the_limit_warning_of_a_stopped_run_brings_continue_back() {
    let mut world = interrupted_on(GO);
    click(&mut world, COMPOSER);
    world.gesture(|app| app.type_text("A separate question"));
    world.settle();
    click(&mut world, DISMISS);
    assert!(!shows(&world, DISMISS));
    assert!(sent(&world, "chat_continue").is_empty());
    click(&mut world, "tile.c.chat.continue");
    assert_eq!(sent(&world, "chat_continue").len(), 1);
    assert!(sent(&world, "chat_send").is_empty());
    assert_eq!(composed(&world), "A separate question");
}

#[test]
fn a_stopped_run_on_the_balance_model_ignores_the_go_limit() {
    let mut world = interrupted_on(BALANCE);
    assert!(!shows(&world, DISMISS));
    assert!(shows(&world, "tile.c.chat.continue"));
    press_chord(&mut world, "mod+enter");
    assert_eq!(sent(&world, "chat_continue").len(), 1);
    assert!(!shows(&world, FILTER));
}

#[test]
fn a_failure_at_a_known_limit_needs_a_choice_before_continuing_until_the_reset() {
    use std::time::Duration;
    let daemon = attnx();
    daemon.on("harness_models", |_| ());
    at_limit(&daemon, 600);
    let mut world = stopped_on(daemon, "rate_limited", GO);
    let request = world.daemon.sent_of("harness_models").pop().unwrap();
    assert!(!shows(&world, &format!("{END}.retry")));
    assert!(shows(&world, &format!("{END}.dismiss")));
    offers(&world.daemon, FIRST_MODELS);
    world.daemon.reply_to(&request, offering(FIRST_MODELS));
    world.settle();
    assert!(title(&world).starts_with("Five-hour limit reached until "));
    let note = named(&world, &format!("{END}.note")).unwrap();
    assert!(
        note.starts_with("If Use balance is on in OpenCode Console"),
        "{note}"
    );
    assert!(!shows(&world, &format!("{END}.retry")));
    press_chord(&mut world, "mod+enter");
    assert!(shows(&world, FILTER));
    assert!(sent(&world, "chat_continue").is_empty());
    press(&mut world, Key::Escape);
    changed(&mut world);
    assert!(
        sent(&world, "harness_models")
            .last()
            .unwrap()
            .get("renew")
            .is_none()
    );
    assert!(world.runtime_rests_for(Duration::from_secs(599)));
    world.advance(Duration::from_secs(600));
    assert!(!shows(&world, &format!("{END}.dismiss")));
    assert!(shows(&world, &format!("{END}.retry")));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_pick_at_the_go_limit_does_not_spend_by_continuing_or_touch_the_draft() {
    let daemon = attnx();
    offers(&daemon, FIRST_MODELS);
    at_limit(&daemon, 600);
    let mut world = stopped_on(daemon, "no_credit", BALANCE);
    click(&mut world, COMPOSER);
    world.gesture(|app| app.type_text("next"));
    world.settle();
    let rows = failed("no_credit", BALANCE);
    emit(&mut world, 2, true, timeline(rows, at(GO)));
    assert!(shows(&world, &format!("{END}.dismiss")));
    assert!(!shows(&world, &format!("{END}.send")));
    click(&mut world, &format!("{END}.dismiss"));
    assert!(sent(&world, "chat_continue").is_empty());
    click(&mut world, &format!("{END}.send"));
    assert_eq!(composed(&world), "next");
    assert!(sent(&world, "chat_send").is_empty());
    assert_eq!(sent(&world, "chat_continue").len(), 1);
}

#[test]
fn closing_the_limit_warning_lets_enter_send_until_the_next_limit() {
    let mut world = limited(GO, 600);
    assert!(!shows(&world, DISMISS));
    send_words(&mut world, "first");
    assert!(sent(&world, "chat_send").is_empty());
    assert!(shows(&world, DISMISS));
    assert_eq!(composed(&world), "first");
    let note = named(&world, "tile.c.chat.failure.note").unwrap();
    assert!(
        note.starts_with("Your message is not sent. If Use balance"),
        "{note}"
    );
    world.gesture(|app| app.type_text(" draft"));
    world.settle();
    click(&mut world, DISMISS);
    assert!(!shows(&world, DISMISS));
    assert!(sent(&world, "chat_send").is_empty());
    assert_eq!(composed(&world), "first draft");
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
    press(&mut world, Key::Enter);
    assert_eq!(composed(&world), "");
    send_words(&mut world, "second");
    assert!(!shows(&world, DISMISS));
    let both = sent(&world, "chat_send");
    assert_eq!(both.len(), 2);
    assert_eq!(both[0]["text"], "first draft");
    assert_eq!(both[0]["send_anyway"], true);
    assert_eq!(both[1]["text"], "second");
    assert_eq!(both[1]["send_anyway"], true);
    world.advance(std::time::Duration::from_secs(601));
    at_limit(&world.daemon, 1200);
    changed(&mut world);
    send_words(&mut world, "third");
    assert!(shows(&world, DISMISS));
    assert_eq!(sent(&world, "chat_send").len(), 2);
}

#[test]
fn escape_closes_the_limit_warning_and_keeps_the_draft() {
    let mut world = limited(GO, 600);
    send_words(&mut world, "wait");
    assert!(shows(&world, DISMISS));
    press(&mut world, Key::Escape);
    assert!(!shows(&world, DISMISS));
    assert_eq!(composed(&world), "wait");
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
    press(&mut world, Key::Enter);
    assert_eq!(sent(&world, "chat_send").len(), 1);
}

#[test]
fn a_queued_picture_sent_past_the_limit_goes_through_a_disconnect() {
    use crate::wire::chat_pictures as pictures;
    let mut world = limited(GO, 600);
    world.daemon.on("chat_send", |_| ());
    world.daemon.on("attachment_put", |_| ());
    let mut state = at(GO);
    state["status"] = json!("working");
    emit(&mut world, 2, true, timeline(rows(), state));
    click(&mut world, COMPOSER);
    let shot = pictures::paste(&mut world, &pictures::png(40, 30));
    world.gesture(|app| app.type_text("afterwards"));
    world.settle();
    press_chord(&mut world, "mod+enter");
    assert!(shows(&world, DISMISS));
    click(&mut world, DISMISS);
    press_chord(&mut world, "mod+enter");
    assert!(sent(&world, "chat_send").is_empty());
    let put = world.daemon.sent_of("attachment_put").remove(0);
    world.daemon.reply_to(&put, pictures::taken(&put));
    world.settle();
    let first = sent(&world, "chat_send").remove(0);
    assert_eq!(first["pictures"], json!([shot]));
    assert_eq!(first["after_turn"], true);
    assert_eq!(first["send_anyway"], true);
    world.daemon.on("chat_send", |_| talked());
    world.reconnect();
    world.settle();
    let sends = sent(&world, "chat_send");
    assert_eq!(sends.len(), 2);
    assert_eq!(sends[1], first);
}

fn refuse_limit(world: &mut World) {
    let first = sent(world, "chat_send").remove(0);
    assert!(first.get("send_anyway").is_none());
    world.daemon.reply_to(
        &first,
        attn_protocol::ChatResultMessage {
            failure: Some(attn_protocol::ChatFailure {
                kind: "rate_limited".into(),
                model: Some(GO.into()),
                text: "Usage limit reached".into(),
                ..Default::default()
            }),
            ..attn_protocol::ChatResultMessage::new()
        },
    );
    world.settle();
}

#[test]
fn a_limit_the_daemon_knew_first_returns_the_whole_draft_before_warning() {
    let daemon = attnx();
    offers(&daemon, FIRST_MODELS);
    daemon.on("chat_send", |_| ());
    let mut world = chat(daemon, chat_session(None), GO);
    send_words(&mut world, "one");
    send_words(&mut world, "two");
    world.gesture(|app| app.type_text("typing"));
    world.settle();
    at_limit(&world.daemon, 600);
    refuse_limit(&mut world);
    assert_eq!(composed(&world), "one\n\ntwo\n\ntyping");
    assert_eq!(sent(&world, "chat_send").len(), 1);
    assert!(shows(&world, DISMISS));
    click(&mut world, DISMISS);
    press(&mut world, Key::Enter);
    let sends = sent(&world, "chat_send");
    assert_eq!(sends.len(), 2);
    assert_eq!(sends[1]["text"], "one\n\ntwo\n\ntyping");
    assert_eq!(sends[1]["send_anyway"], true);
}

#[test]
fn a_limited_draft_waits_for_enter_on_the_other_model_and_never_approves_the_next_one() {
    let mut world = limited(GO, 600);
    send_words(&mut world, "wait");
    press_chord(&mut world, "mod+enter");
    assert!(shows(&world, FILTER));
    assert!(sent(&world, "chat_send").is_empty());
    press(&mut world, Key::Left);
    press(&mut world, Key::Down);
    assert_eq!(marked(&world).as_deref(), Some("OpenCode"));
    press(&mut world, Key::Right);
    press(&mut world, Key::Enter);
    assert_eq!(models_picked(&world), [json!(BALANCE)]);
    emit(&mut world, 2, true, timeline(rows(), at(BALANCE)));
    assert!(!shows(&world, DISMISS));
    assert!(sent(&world, "chat_send").is_empty());
    assert_eq!(composed(&world), "wait");
    emit(&mut world, 3, true, timeline(rows(), at(GO)));
    assert!(!shows(&world, DISMISS));
    emit(&mut world, 4, true, timeline(rows(), at(BALANCE)));
    press(&mut world, Key::Enter);
    let sends = sent(&world, "chat_send");
    assert_eq!(sends.len(), 1);
    assert_eq!(sends[0]["text"], "wait");
    assert!(sends[0].get("send_anyway").is_none());
}

#[test]
fn a_command_that_changes_the_model_goes_through_at_the_go_limit() {
    for command in ["/model opencode/glm", "/effort low"] {
        let mut world = limited(GO, 600);
        send_words(&mut world, command);
        assert!(!shows(&world, DISMISS), "{command}");
        let sends = sent(&world, "chat_send");
        assert_eq!(sends.len(), 1, "{command}");
        assert_eq!(sends[0]["text"], command);
        assert!(sends[0].get("send_anyway").is_none());
    }
}

#[test]
fn emptying_a_limited_draft_retires_its_warning() {
    let mut world = limited(GO, 600);
    send_words(&mut world, "x");
    assert!(shows(&world, DISMISS));
    press(&mut world, Key::Backspace);
    assert_eq!(composed(&world), "");
    assert!(!shows(&world, DISMISS));
    world.gesture(|app| app.type_text("new words"));
    world.settle();
    assert!(!shows(&world, DISMISS));
    press(&mut world, Key::Enter);
    assert!(shows(&world, DISMISS));
    assert_eq!(composed(&world), "new words");
    assert!(sent(&world, "chat_send").is_empty());
}

#[test]
fn a_warned_follow_up_can_still_be_sent_while_the_run_goes_on_answering() {
    let mut world = limited(GO, 600);
    let mut working = at(GO);
    working["status"] = json!("working");
    emit(&mut world, 2, true, timeline(rows(), working.clone()));
    send_words(&mut world, "also check the tests");
    assert!(shows(&world, DISMISS));
    let mut later = rows();
    later.as_array_mut().unwrap().push(json!({
        "_tag":"assistant", "id":"a2", "entry":5, "text":"Next I run the tests."
    }));
    emit(&mut world, 3, true, timeline(later, working));
    assert_eq!(composed(&world), "also check the tests");
    assert!(shows(&world, DISMISS));
    assert!(sent(&world, "chat_send").is_empty());
    click(&mut world, DISMISS);
    press(&mut world, Key::Enter);
    let sends = sent(&world, "chat_send");
    assert_eq!(sends.len(), 1);
    assert_eq!(sends[0]["text"], "also check the tests");
    assert_eq!(sends[0]["send_anyway"], true);
    assert!(sends[0].get("after_turn").is_none());
}

#[test]
fn a_prompt_from_history_needs_its_own_attempt_at_the_limit() {
    let mut world = limited(GO, 600);
    let mut history = rows();
    history.as_array_mut().unwrap().push(json!({
        "_tag":"user", "id":"u2", "entry":5, "text":"Check the fix"
    }));
    emit(&mut world, 2, true, timeline(history, at(GO)));
    send_words(&mut world, "different draft");
    assert!(shows(&world, DISMISS));
    press_chord(&mut world, "ctrl+r");
    press(&mut world, Key::Enter);
    assert_eq!(composed(&world), "Check the fix");
    assert!(!shows(&world, DISMISS));
    press_chord(&mut world, "mod+a");
    press(&mut world, Key::Backspace);
    press(&mut world, Key::Up);
    press(&mut world, Key::Enter);
    assert!(shows(&world, DISMISS));
    press(&mut world, Key::Up);
    assert_eq!(composed(&world), "Fix the bug");
    assert!(!shows(&world, DISMISS));
    assert!(sent(&world, "chat_send").is_empty());
}

#[test]
fn closing_the_limit_warning_of_one_chat_sends_only_that_chats_words() {
    let daemon = attnx();
    offers(&daemon, FIRST_MODELS);
    at_limit(&daemon, 600);
    let mut world = waiting_on(daemon, at(GO));
    world.gesture(|app| app.resize((1800.0, 900.0)));
    world.settle();
    press(&mut world, Key::Enter);
    assert!(shows(&world, "tile.d.chat.failure.dismiss"));
    click(&mut world, COMPOSER);
    world.gesture(|app| app.type_text("here"));
    world.settle();
    assert!(!shows(&world, DISMISS));
    assert!(sent(&world, "chat_send").is_empty());
    click(&mut world, "tile.d.chat.failure.dismiss");
    press(&mut world, Key::Enter);
    let sends = sent(&world, "chat_send");
    assert_eq!(sends.len(), 1);
    assert_eq!(sends[0]["session_id"], OTHER);
    assert_eq!(sends[0]["text"], "words in d");
    assert_eq!(composed(&world), "here");
}

#[test]
fn losing_go_clears_the_draft_warning_until_the_next_attempt() {
    let mut world = limited(GO, 600);
    send_words(&mut world, "save this");
    assert!(shows(&world, DISMISS));
    connected(
        &world.daemon,
        FIRST_MODELS,
        ["ChatGPT", "Anthropic key", "OpenCode"],
    );
    changed(&mut world);
    assert!(!shows(&world, DISMISS));
    assert!(chip(&world).contains("not on this key"));
    offers(&world.daemon, FIRST_MODELS);
    at_limit(&world.daemon, 600);
    changed(&mut world);
    assert!(!shows(&world, DISMISS));
    assert_eq!(composed(&world), "save this");
    assert!(sent(&world, "chat_send").is_empty());
}

#[test]
fn a_draft_at_its_limit_names_the_day_and_wakes_once_without_sending() {
    use std::time::Duration;
    let mut world = limited(GO, 86400);
    send_words(&mut world, "save this");
    let line = named(&world, "tile.c.chat.failure.says").unwrap();
    let when = line.strip_prefix("Five-hour limit reached until ").unwrap();
    assert!(when.starts_with(char::is_alphabetic), "{when}");
    changed(&mut world);
    assert!(
        sent(&world, "harness_models")
            .last()
            .unwrap()
            .get("renew")
            .is_none()
    );
    click(&mut world, "tile.c.chat.failure.choose_model");
    draft_saves(&mut world);
    assert!(world.runtime_rests_for(Duration::from_secs(86399)));
    world.advance(Duration::from_secs(86400));
    assert!(world.runtime_is_at_rest());
    press(&mut world, Key::Escape);
    assert!(!shows(&world, DISMISS));
    assert_eq!(composed(&world), "save this");
    assert!(sent(&world, "chat_send").is_empty());
    press(&mut world, Key::Enter);
    let sends = sent(&world, "chat_send");
    assert_eq!(sends.len(), 1);
    assert!(sends[0].get("send_anyway").is_none());
}

#[test]
fn a_late_limit_read_does_not_warn_of_a_replacement_draft() {
    let daemon = attnx();
    offers(&daemon, FIRST_MODELS);
    daemon.on("chat_send", |_| ());
    let mut world = chat(daemon, chat_session(None), GO);
    send_words(&mut world, "x");
    world.daemon.on("chat_providers", |_| ());
    refuse_limit(&mut world);
    let check = world.daemon.sent_of("chat_providers").pop().unwrap();
    assert_eq!(composed(&world), "x");
    press(&mut world, Key::Backspace);
    assert_eq!(composed(&world), "");
    world.gesture(|app| app.type_text("new words"));
    world.settle();
    world.daemon.reply_to(&check, limited_account(600));
    world.settle();
    assert!(!shows(&world, DISMISS));
    assert_eq!(composed(&world), "new words");
    press(&mut world, Key::Enter);
    assert!(shows(&world, DISMISS));
    assert_eq!(sent(&world, "chat_send").len(), 1);
}

#[test]
fn a_message_refused_past_the_limit_comes_back_to_the_composer() {
    let mut world = limited(GO, 600);
    world.daemon.on("chat_send", |_| ());
    send_words(&mut world, "please wait");
    click(&mut world, DISMISS);
    press(&mut world, Key::Enter);
    refuse_send(&mut world, "storage_failed");
    assert_eq!(composed(&world), "please wait");
    assert!(!shows(&world, DISMISS));
    assert_eq!(sent(&world, "chat_send").len(), 1);
}

#[test]
fn connect_and_replace_key_keep_the_paste_out_of_the_chat_when_a_refresh_accepts_a_key() {
    for (kind, state) in [("signed_out", "none"), ("key_refused", "refused")] {
        let daemon = attnx();
        connected(&daemon, FIRST_MODELS, ["ChatGPT", state, "OpenCode Go"]);
        let mut world = stopped_on(daemon, kind, "anthropic/claude");
        press_chord(&mut world, "mod+enter");
        assert_eq!(focused(&world).as_deref(), Some(FIELD));
        offers(&world.daemon, FIRST_MODELS);
        since(&world.daemon, "anthropic", Some(LATER));
        changed(&mut world);
        world.daemon.on("set_setting", |_| {
            check(true, "Anthropic accepted the key.")
        });
        paste(&mut world, "sk-ant-made-up");
        press(&mut world, Key::Enter);
        assert!(sent(&world, "chat_send").is_empty());
        assert_eq!(
            sets(&world),
            [(json!("attnx.anthropic_key"), json!("sk-ant-made-up"))]
        );
        assert_eq!(composed(&world), "");
        if kind == "key_refused" {
            assert_eq!(title(&world), "Your new API key was accepted");
        }
        assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
        assert!(sent(&world, "chat_continue").is_empty());
    }
}

#[test]
fn a_draft_and_an_edit_of_an_earlier_message_each_need_their_own_limit_warning() {
    let mut world = limited(GO, 600);
    world.daemon.on_page(
        "chat_tree",
        |_| json!({"places":[{"entry":1, "after":0, "goes_on":true,"said":"Fix the bug"}]}),
    );
    world.daemon.on_page("chat_rows", |_| json!({"rows":[]}));
    let mut state = at(GO);
    state["place"] = json!(1);
    state["branches"] = json!(1);
    emit(&mut world, 2, true, timeline(rows(), state));
    send_words(&mut world, "the draft");
    assert!(shows(&world, DISMISS));
    click(&mut world, "tile.c.chat.edit.1");
    assert_eq!(composed(&world), "Fix the bug");
    assert!(!shows(&world, DISMISS));
    press(&mut world, Key::Enter);
    assert!(shows(&world, DISMISS));
    press_chord(&mut world, "mod+enter");
    assert!(shows(&world, FILTER));
    press(&mut world, Key::Escape);
    press(&mut world, Key::Escape);
    assert_eq!(composed(&world), "the draft");
    assert!(!shows(&world, DISMISS));
    assert!(sent(&world, "chat_send").is_empty());
}
