use std::time::Duration;

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    ChatConnection, ChatPayer, ChatProvider, ChatProvidersResultMessage, HarnessModel,
    HarnessModelsResultMessage, Session, SessionStateChangedMessage,
};
use attn_testkit::tree::{below, pane, row as split};
use attn_testkit::{Daemon, Target, World, key_event, message};
use rune::Key;
use serde_json::{Value, json};

use super::chat_sign_in::with_opencode;
use super::chat_tile::{
    COMPOSER, OTHER_SESSION, arrange, chat_session, emit, failure, focused, idle, in_error_ink,
    press, press_chord, refused, says, start_as, start_with, talked, themed, timeline, two_chats,
    two_chats_with,
};

const CARD: &str = "tile.c.chat.failed.end";
const BAR: &str = "tile.c.chat.failure";
const PICK_BAR: &str = "tile.c.chat.pick_failure";
const PRESS_BAR: &str = "tile.c.chat.refused";

fn has(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn named(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key))?.name
}

fn click(world: &mut World, key: &str) {
    world.gesture(|app| app.click(Target::key(key)));
    world.settle();
}

/// What the person can press on the card or the bar, in order, beside the button that every one has to close it.
fn offers(world: &World, under: &str) -> Vec<String> {
    assert!(
        has(world, &format!("{under}.dismiss")),
        "{}",
        world.screen()
    );
    let within = match under {
        CARD => format!("{CARD}.card"),
        bar => bar.to_owned(),
    };
    (world.screen().descendants(Target::key(within)).into_iter())
        .filter(|node| {
            (node.key.as_deref()).is_some_and(|key| key.starts_with(&format!("{under}.")))
                && node.role == "button"
        })
        .filter_map(|node| node.name)
        .filter(|name| name != "Dismiss")
        .collect()
}

/// The sentence of the line that is left of a failure that is over.
fn line(world: &World) -> Option<String> {
    assert!(!has(world, &format!("{CARD}.card")), "{}", world.screen());
    assert!(!has(world, BAR), "{}", world.screen());
    named(world, &format!("{CARD}.fold"))
}

fn dismissed(world: &World) -> usize {
    world.daemon.sent_of("chat_dismiss_failure").len()
}

fn connection(id: &str, name: &str) -> ChatConnection {
    ChatConnection {
        id: id.into(),
        name: name.into(),
        serves: vec![id.into()],
        state: "connected".into(),
        payers: Some(vec![ChatPayer {
            serves: id.into(),
            label: format!("{name} key"),
            ..ChatPayer::default()
        }]),
        ..ChatConnection::default()
    }
}

/// OpenCode with two providers behind it, as attn's own harness has.
fn with_two_providers(status: &'static str) -> Daemon {
    with_north(status, connection("north", "North"))
}

fn with_north(status: &'static str, north: ChatConnection) -> Daemon {
    let daemon = with_opencode(Daemon::scripted());
    daemon.on("harness_models", |_| {
        let offered = |provider: &str, id: &str| HarnessModel {
            provider: provider.into(),
            access: attn_protocol::ModelCapabilitySupport::Supported,
            ..super::settings::harness_catalogs::model("opencode", id, id, None, &[])
        };
        message(HarnessModelsResultMessage {
            success: true,
            models: vec![
                offered("north", "north/model-a"),
                offered("north", "north/model-c"),
                offered("south", "south/model-b"),
            ],
            ..HarnessModelsResultMessage::new()
        })
    });
    daemon.on("chat_providers", move |_| {
        message(ChatProvidersResultMessage {
            agent: "opencode".into(),
            success: true,
            provider: Some(ChatProvider {
                id: "script".into(),
                name: "Script".into(),
                kind: "script".into(),
                status: attn_protocol::ChatProviderStatus::from_wire(status),
                sign_in: vec!["terminal".into()],
                connections: Some(vec![north.clone(), connection("south", "South")]),
                can_install: Some(true),
                ..ChatProvider::default()
            }),
            ..ChatProvidersResultMessage::new()
        })
    });
    daemon.on("chat_continue", |_| talked());
    daemon.on("chat_dismiss_failure", |_| talked());
    daemon.on("chat_send", |_| talked());
    daemon
}

fn told(kind: &str, more: Value) -> Value {
    let mut told = failure(kind, "", "HTTP 400: the raw error");
    told["model"] = json!("north/model-a");
    for (field, value) in more.as_object().unwrap() {
        told[field] = value.clone();
    }
    told
}

fn ended(failure: Value) -> Value {
    json!({"_tag": "end", "id": "end", "entry": 90, "outcome": "failed", "failure": failure})
}

fn signed_out() -> ChatConnection {
    ChatConnection {
        state: "ended".into(),
        ..connection("north", "North")
    }
}

fn said() -> Value {
    json!({"_tag": "user", "id": "u0", "entry": 1, "text": "Go on"})
}

fn on(model: &str) -> Value {
    let mut state = idle();
    state["model"]["model"] = json!(model);
    state
}

fn on_north() -> Value {
    on("north/model-a")
}

fn long_chat(end: Value) -> Vec<Value> {
    let mut rows = vec![json!({"_tag": "user", "id": "u1", "entry": 1, "text": "Go on"})];
    rows.extend((2..80).map(|entry| {
        json!({"_tag": "assistant", "id": format!("a{entry}"), "entry": entry,
               "text": format!("Line {entry} of a long answer.")})
    }));
    rows.push(end);
    rows
}

fn wheel(world: &mut World, dy: f32) {
    let [x, y, _, h] = world.rect("tile.c.chat");
    world.gesture(|app| {
        app.runtime
            .wheel((x + 16.0) as f32, (y + h / 2.0) as f32, dy)
    });
    world.settle();
}

fn failed_session(kind: &str) -> Session {
    Session {
        state: attn_protocol::SessionState::Idle,
        failure: Some(attn_protocol::ChatFailureKind::from_wire(kind)),
        ..chat_session(None)
    }
}

#[test]
fn each_failure_says_what_is_wrong_and_offers_only_the_steps_that_help() {
    let now = 4102444800i64;
    for (status, failure, sentence, steps) in [
        (
            "ready",
            told("no_credit", json!({"model": "south/model-b"})),
            "Account is out of credit",
            vec!["Choose another model"],
        ),
        (
            "ready",
            told("rate_limited", json!({})),
            "Usage limit reached",
            vec!["Choose another model"],
        ),
        (
            "ready",
            told("rate_limited", json!({"limit": "Weekly limit"})),
            "Weekly limit reached",
            vec!["Choose another model"],
        ),
        (
            "ready",
            told(
                "rate_limited",
                json!({"limit": "Weekly limit", "resets_at": now}),
            ),
            "Weekly limit reached until ",
            vec!["Choose another model"],
        ),
        (
            "ready",
            told("overloaded", json!({})),
            "The provider is unavailable right now",
            vec!["Choose another model"],
        ),
        (
            "ready",
            told("model_not_offered", json!({})),
            "This model is not available",
            vec!["Choose another model"],
        ),
        (
            "ready",
            told("context_full", json!({})),
            "This chat is too long for the model",
            vec!["Compact", "Hide details"],
        ),
        (
            "ready",
            told("agent_exited", json!({})),
            "Agent stopped unexpectedly",
            vec!["Hide details"],
        ),
        (
            "ready",
            told("not_started", json!({})),
            "Agent did not start",
            vec!["Hide details"],
        ),
        (
            "not_installed",
            told("not_started", json!({})),
            "Agent did not start",
            vec!["Install", "Hide details"],
        ),
        (
            "ready",
            told("attn_failed", json!({})),
            "attn ran into a problem",
            vec!["Hide details"],
        ),
        (
            "ready",
            told("storage_failed", json!({})),
            "attn could not read or save this chat",
            vec!["Hide details"],
        ),
        (
            "ready",
            told("a_kind_from_later", json!({})),
            "Something went wrong",
            vec!["Hide details"],
        ),
    ] {
        let kind = failure["kind"].as_str().unwrap().to_owned();
        let model = failure["model"].as_str().unwrap().to_owned();
        let mut world = start_as(with_two_providers(status), failed_session(&kind));
        emit(
            &mut world,
            1,
            true,
            timeline(json!([said(), ended(failure)]), on(&model)),
        );
        let title = named(&world, &format!("{CARD}.title")).unwrap_or_default();
        match sentence.ends_with(' ') {
            true => assert!(
                title.starts_with(sentence) && title.len() > sentence.len(),
                "{title}"
            ),
            false => assert_eq!(title, sentence),
        }
        let details = format!("{CARD}.details");
        if has(&world, &details) {
            assert!(
                !has(&world, &format!("{CARD}.error")),
                "{kind} folds its error"
            );
            click(&mut world, &details);
        }
        assert_eq!(offers(&world, CARD), steps, "{kind} while {status}");
        assert_eq!(
            named(&world, &format!("{CARD}.error")).as_deref(),
            Some("HTTP 400: the raw error"),
            "{kind}"
        );
        assert!(!has(&world, BAR), "{kind}: the card in view needs no bar");
        assert!(
            !has(&world, "tile.c.chat.continue"),
            "{kind}: the card has the way on"
        );
    }
}

#[test]
fn a_provider_that_did_not_answer_is_told_apart_by_its_connection_as_it_is_now() {
    let signed_in_as = |state: &str| ChatConnection {
        state: state.into(),
        sign_in_name: Some("NorthChat".into()),
        ..connection("north", "North")
    };
    let keyed = |state: &str| ChatConnection {
        state: state.into(),
        ..connection("north", "North")
    };
    for (kind, north, sentence, steps) in [
        (
            "signed_out",
            signed_in_as("ended"),
            "Your sign-in has ended",
            vec!["Sign in"],
        ),
        (
            "signed_out",
            signed_in_as("none"),
            "The provider is not connected",
            vec!["Connect"],
        ),
        (
            "signed_out",
            keyed("none"),
            "The provider is not connected",
            vec!["Connect"],
        ),
        (
            "signed_out",
            signed_in_as("connected"),
            "You are not signed in",
            vec![],
        ),
        (
            "signed_out",
            keyed("refused"),
            "Your API key was rejected",
            vec!["Replace key", "Choose another model"],
        ),
        (
            "key_refused",
            keyed("refused"),
            "Your API key was rejected",
            vec!["Replace key", "Choose another model"],
        ),
        (
            "key_refused",
            keyed("connected"),
            "Your API key was rejected",
            vec!["Replace key", "Choose another model"],
        ),
    ] {
        let state = north.state.clone();
        let mut world = start_as(with_north("ready", north), failed_session(kind));
        let rows = json!([said(), ended(told(kind, json!({})))]);
        emit(&mut world, 1, true, timeline(rows, on_north()));
        assert_eq!(
            named(&world, &format!("{CARD}.title")).as_deref(),
            Some(sentence),
            "{state}"
        );
        assert_eq!(offers(&world, CARD), steps, "{kind} while {state}");
    }

    for (status, steps) in [
        ("signed_out", Some("Sign in")),
        ("unconfirmed", Some("Sign in")),
        ("ready", None),
    ] {
        let daemon = with_opencode(Daemon::scripted());
        daemon.on("chat_providers", move |_| {
            super::chat_sign_in::providers(status)
        });
        let mut world = start_as(daemon, failed_session("signed_out"));
        let rows = json!([said(), ended(told("signed_out", json!({})))]);
        emit(&mut world, 1, true, timeline(rows, on_north()));
        let said = match steps {
            Some(step) => {
                assert_eq!(offers(&world, CARD), [step], "{status}");
                named(&world, &format!("{CARD}.title"))
            }
            None => line(&world),
        };
        assert_eq!(said.as_deref(), Some("You are not signed in"), "{status}");
    }
}

#[test]
fn a_chat_with_no_model_says_to_choose_one() {
    let mut world = start_as(
        with_two_providers("ready"),
        failed_session("model_not_offered"),
    );
    let end = ended(told(
        "model_not_offered",
        json!({"details": "Choose a model for this chat", "no_model": true}),
    ));
    let rows = json!([said(), end]);
    emit(&mut world, 1, true, timeline(rows.clone(), on("")));
    assert_eq!(
        named(&world, &format!("{CARD}.title")).as_deref(),
        Some("Choose a model for this chat")
    );
    assert!(
        !has(&world, &format!("{CARD}.error")),
        "it is not said twice"
    );
    assert_eq!(offers(&world, CARD), ["Choose another model"]);

    emit(&mut world, 2, true, timeline(rows, on_north()));
    assert_eq!(
        line(&world).as_deref(),
        Some("Choose a model for this chat"),
        "the model picked since is not the one that failed"
    );

    let mut rewritten = start_as(
        with_two_providers("ready"),
        failed_session("model_not_offered"),
    );
    let end_rewritten = ended(told(
        "model_not_offered",
        json!({"details": "completely rewritten prompt", "no_model": true}),
    ));
    emit(
        &mut rewritten,
        1,
        true,
        timeline(json!([said(), end_rewritten]), on("")),
    );
    assert_eq!(
        named(&rewritten, &format!("{CARD}.title")).as_deref(),
        Some("Choose a model for this chat")
    );
}

#[test]
fn a_model_that_a_harness_refuses_unnamed_is_told_in_attns_words() {
    let mut world = start_as(
        with_two_providers("ready"),
        failed_session("model_not_offered"),
    );
    let end = ended(failure("model_not_offered", "", "HTTP 404: the raw error"));
    emit(
        &mut world,
        1,
        true,
        timeline(json!([said(), end]), on_north()),
    );
    assert_eq!(
        named(&world, &format!("{CARD}.title")).as_deref(),
        Some("This model is not available")
    );
    assert_eq!(
        named(&world, &format!("{CARD}.error")).as_deref(),
        Some("HTTP 404: the raw error")
    );
}

#[test]
fn another_model_of_a_provider_that_is_signed_out_does_not_help_and_another_harness_does() {
    let mut world = start_as(
        with_north("ready", signed_out()),
        failed_session("signed_out"),
    );
    let mut end = ended(told("signed_out", json!({})));
    end["harness"] = json!("opencode");
    let rows = json!([said(), end]);
    let title = |world: &World| named(world, &format!("{CARD}.title"));
    for (n, state) in [(1, on_north()), (2, on("north/model-c"))] {
        emit(&mut world, n, true, timeline(rows.clone(), state));
        assert_eq!(title(&world).as_deref(), Some("Your sign-in has ended"));
        assert_eq!(offers(&world, CARD), ["Sign in"], "after {n} picks");
    }
    let south = timeline(rows.clone(), on("south/model-b"));
    emit(&mut world, 3, true, south);
    assert_eq!(line(&world).as_deref(), Some("Your sign-in has ended"));

    let mut elsewhere = on("opus");
    elsewhere["model"]["harness"] = json!("claude");
    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            agent: "claude".into(),
            ..failed_session("signed_out")
        },
        ..SessionStateChangedMessage::new()
    });
    emit(&mut world, 4, true, timeline(rows, elsewhere));
    assert_eq!(line(&world).as_deref(), Some("Your sign-in has ended"));
}

#[test]
fn a_chat_attn_cannot_store_says_so_whatever_its_last_run_ended_with() {
    let stopped = json!({"_tag": "end", "id": "end", "entry": 90, "outcome": "interrupted"});
    for end in [stopped, ended(told("overloaded", json!({})))] {
        let mut world = start_as(
            with_two_providers("ready"),
            failed_session("storage_failed"),
        );
        emit(
            &mut world,
            1,
            true,
            timeline(json!([said(), end]), on_north()),
        );
        assert_eq!(
            named(&world, &format!("{BAR}.says")).as_deref(),
            Some("attn could not read or save this chat"),
            "{}",
            world.screen()
        );
        assert!(offers(&world, BAR).is_empty());
        assert!(
            !has(&world, &format!("{CARD}.card")),
            "one place tells of it: {}",
            world.screen()
        );
    }
}

#[test]
fn a_chat_whose_agent_lost_its_conversation_still_shows_why_it_failed() {
    let mut world = start_as(with_two_providers("ready"), failed_session("not_started"));
    let reset =
        json!({"_tag": "notice", "id": "n", "entry": 91, "event": "reset", "text": "Starts anew"});
    let rows = json!([said(), ended(told("not_started", json!({}))), reset]);
    emit(&mut world, 1, true, timeline(rows, on_north()));
    assert_eq!(offers(&world, CARD), ["Details"]);
}

#[test]
fn a_failure_out_of_sight_stands_above_the_composer_and_leaves_when_its_card_comes_back() {
    for (kind, sentence, steps) in [
        ("attn_failed", "attn ran into a problem", vec!["Details"]),
        (
            "signed_out",
            "Your sign-in has ended",
            vec!["Details", "Sign in"],
        ),
    ] {
        let mut world = start_as(with_north("ready", signed_out()), failed_session(kind));
        let rows = long_chat(ended(told(kind, json!({}))));
        emit(&mut world, 1, true, timeline(json!(rows), on_north()));
        assert!(
            has(&world, &format!("{CARD}.card")) && !has(&world, BAR),
            "{}",
            world.screen()
        );

        wheel(&mut world, 900.0);
        assert_eq!(
            named(&world, &format!("{BAR}.says")).as_deref(),
            Some(sentence),
            "{}",
            world.screen()
        );
        assert_eq!(offers(&world, BAR), steps);
        let bar = world.rect(BAR);
        let composer = world.rect("tile.c.chat.composer.card");
        assert!(bar[1] + bar[3] <= composer[1], "{bar:?} {composer:?}");
        assert!(!has(&world, &format!("{BAR}.error")));
        click(&mut world, &format!("{BAR}.details"));
        assert_eq!(
            named(&world, &format!("{BAR}.error")).as_deref(),
            Some("HTTP 400: the raw error")
        );
        world.advance(Duration::from_secs(1));
        assert!(
            world.runtime_is_at_rest(),
            "a failure that stands draws nothing anew"
        );

        wheel(&mut world, -90000.0);
        assert!(
            has(&world, &format!("{CARD}.card")) && !has(&world, BAR),
            "{}",
            world.screen()
        );
    }
}

#[test]
fn a_model_picked_after_the_failure_leaves_a_line_that_opens_to_its_error() {
    let mut world = start_as(with_two_providers("ready"), failed_session("no_credit"));
    let end = ended(told("no_credit", json!({})));
    let rows = |more: Option<Value>| {
        let rows = [said(), end.clone()].into_iter().chain(more);
        json!(rows.collect::<Vec<_>>())
    };
    emit(&mut world, 1, true, timeline(rows(None), on_north()));
    assert_eq!(offers(&world, CARD), ["Choose another model"]);

    let picked =
        json!({"_tag": "notice", "id": "n", "entry": 91, "event": "model", "text": "Now on South"});
    let after = timeline(rows(Some(picked)), on("south/model-b"));
    emit(&mut world, 2, true, after);
    assert_eq!(line(&world).as_deref(), Some("Account is out of credit"));
    assert!(!has(&world, &format!("{CARD}.error")));
    click(&mut world, &format!("{CARD}.fold"));
    assert_eq!(
        named(&world, &format!("{CARD}.error")).as_deref(),
        Some("HTTP 400: the raw error")
    );
    assert!(world.daemon.sent_of("chat_continue").is_empty());
}

#[test]
fn a_dismissed_card_leaves_a_line_and_the_keyboard_in_the_composer() {
    for press_it in [true, false] {
        let mut world = start_as(with_two_providers("ready"), failed_session("agent_exited"));
        let rows = json!([said(), ended(told("agent_exited", json!({})))]);
        emit(&mut world, 1, true, timeline(rows, on_north()));
        click(&mut world, "tile.c.chat.composer");
        match press_it {
            true => click(&mut world, &format!("{CARD}.dismiss")),
            false => press(&mut world, Key::Escape),
        }
        assert_eq!(dismissed(&world), 1);
        world.daemon.emit(SessionStateChangedMessage {
            session: chat_session(None),
            ..SessionStateChangedMessage::new()
        });
        world.settle();
        assert_eq!(line(&world).as_deref(), Some("Agent stopped unexpectedly"));
        let focused = world.screen().focused().and_then(|node| node.key);
        assert_eq!(focused.as_deref(), Some("tile.c.chat.composer"));
        assert!(world.daemon.sent_of("chat_continue").is_empty());
        world.advance(Duration::from_secs(1));
        assert!(world.runtime_is_at_rest());
    }
}

#[test]
fn the_line_of_a_fixed_failure_can_be_dismissed_while_the_chat_is_marked_as_failed() {
    for press_it in [true, false] {
        let mut world = start_as(with_two_providers("ready"), failed_session("rate_limited"));
        let end = ended(told("rate_limited", json!({"resets_at": 1})));
        emit(
            &mut world,
            1,
            true,
            timeline(json!([said(), end]), on_north()),
        );
        assert!(line(&world).is_some() && !has(&world, &format!("{CARD}.card")));
        click(&mut world, "tile.c.chat.composer");
        match press_it {
            true => click(&mut world, &format!("{CARD}.dismiss")),
            false => press(&mut world, Key::Escape),
        }
        assert_eq!(dismissed(&world), 1);
        world.daemon.emit(SessionStateChangedMessage {
            session: chat_session(None),
            ..SessionStateChangedMessage::new()
        });
        world.settle();
        assert!(line(&world).is_some() && !has(&world, &format!("{CARD}.dismiss")));
    }
}

#[test]
fn a_card_stands_in_the_middle_of_its_chat() {
    let mut world = start_as(with_two_providers("ready"), failed_session("no_credit"));
    world.gesture(|app| app.resize((1600.0, 900.0)));
    let rows = json!([said(), ended(told("no_credit", json!({})))]);
    emit(&mut world, 1, true, timeline(rows, on_north()));
    let mut middle = |key: &str| {
        let [x, _, w, _] = world.rect(key);
        x + w / 2.0
    };
    let apart = middle(&format!("{CARD}.card")) - middle("tile.c.chat.composer.card");
    assert!(apart.abs() < 1.0, "{apart}");
}

#[test]
fn compacting_a_chat_that_grew_too_long_closes_its_card() {
    let mut world = start_as(with_two_providers("ready"), failed_session("context_full"));
    let mut rows = vec![ended(told("context_full", json!({"details": ""})))];
    emit(&mut world, 1, true, timeline(json!(rows), on_north()));
    press_chord(&mut world, "mod+enter");
    assert_eq!(world.daemon.sent_of("chat_send")[0]["text"], "/compact");
    assert!(world.daemon.sent_of("chat_continue").is_empty());

    rows.push(json!({"_tag": "notice", "id": "n", "entry": 91, "event": "compacted", "text": "Compacted"}));
    emit(&mut world, 2, true, timeline(json!(rows), on_north()));
    assert_eq!(
        line(&world).as_deref(),
        Some("This chat is too long for the model")
    );
}

#[test]
fn a_chat_attn_cannot_store_shows_its_failure_and_what_waits_until_a_message_goes_on() {
    let mut world = start_as(with_two_providers("ready"), chat_session(None));
    let mut state = on_north();
    (state["status"], state["since"]) = (json!("working"), json!(0));
    state["inbox"] = json!([{"id": "w1", "text": "Then run the tests", "steer": false}]);
    let said = json!({"_tag": "user", "id": "u1", "entry": 1, "text": "Go on"});
    emit(&mut world, 1, true, timeline(json!([said]), state));
    let works = ["tile.c.chat.status", "tile.c.chat.stop"];
    assert!(
        works.iter().all(|key| has(&world, key)),
        "{}",
        world.screen()
    );

    world.daemon.emit(SessionStateChangedMessage {
        session: failed_session("storage_failed"),
        ..SessionStateChangedMessage::new()
    });
    world.settle();
    assert!(
        !works.iter().any(|key| has(&world, key)),
        "a failed chat does not look at work: {}",
        world.screen()
    );
    assert_eq!(
        named(&world, &format!("{BAR}.says")).as_deref(),
        Some("attn could not read or save this chat"),
        "no row tells of it, so the bar does: {}",
        world.screen()
    );
    assert!(offers(&world, BAR).is_empty());
    let waiting = |world: &World| {
        let (screen, tray) = (world.screen(), Target::key("tile.c.chat.queue_tray"));
        if screen.find(tray.clone()).is_none() {
            return Vec::new();
        }
        (screen.descendants(tray).iter())
            .filter_map(|node| node.name.clone())
            .collect::<Vec<_>>()
    };
    let tray = waiting(&world);
    assert!(
        tray.iter().any(|said| said.contains("Then run the tests")),
        "{tray:?}"
    );
    assert!(tray.iter().any(|said| said == "Waiting"), "{tray:?}");

    click(&mut world, "tile.c.chat.composer");
    world.gesture(|app| app.type_text("Again"));
    world.settle();
    press(&mut world, Key::Enter);
    assert_eq!(world.daemon.sent_of("chat_send").len(), 1);

    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            state: attn_protocol::SessionState::Working,
            ..chat_session(None)
        },
        ..SessionStateChangedMessage::new()
    });
    let sent = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Go on"},
        {"_tag": "user", "id": "w1", "entry": 2, "text": "Then run the tests"},
    ]);
    emit(
        &mut world,
        2,
        true,
        timeline(sent, json!({"status": "working", "since": 0})),
    );
    assert!(
        !has(&world, BAR) && waiting(&world).is_empty(),
        "{}",
        world.screen()
    );
}

#[test]
fn an_agent_whose_chat_failed_carries_the_failed_mark_until_it_works_again() {
    let mut world = start_as(
        with_two_providers("ready"),
        failed_session("storage_failed"),
    );
    let marks = |world: &World| {
        (world.screen().all(Target::role("button")).into_iter())
            .filter(|node| {
                node.key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("sidebar."))
            })
            .filter(|node| {
                [&node.name, &node.value]
                    .into_iter()
                    .flatten()
                    .any(|said| said.contains("failed"))
            })
            .count()
    };
    assert_eq!(
        marks(&world),
        1,
        "the mark needs no open chat: {}",
        world.screen()
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest(), "the mark stands still");

    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            state: attn_protocol::SessionState::Working,
            ..chat_session(None)
        },
        ..SessionStateChangedMessage::new()
    });
    world.settle();
    assert_eq!(marks(&world), 0, "{}", world.screen());
}

#[test]
fn the_first_step_of_a_failure_answers_the_keys_of_continue() {
    let mut world = start_as(with_two_providers("ready"), failed_session("overloaded"));
    emit(
        &mut world,
        1,
        true,
        timeline(json!([ended(told("overloaded", json!({})))]), on_north()),
    );
    press_chord(&mut world, "mod+enter");
    assert!(world.daemon.sent_of("chat_continue").is_empty());
    assert!(
        has(&world, "settings.route-picker.filter"),
        "{}",
        world.screen()
    );
    press(&mut world, Key::Escape);
}

#[test]
fn a_chat_whose_agent_attn_could_not_end_shows_that_it_failed_and_does_not_look_at_work() {
    let mut world = start_as(with_two_providers("ready"), failed_session("attn_failed"));
    let mut state = on_north();
    (state["status"], state["since"]) = (json!("working"), json!(0));
    let thought = json!({"_tag": "reasoning", "id": "t", "entry": 90, "text": "Let me see", "streaming": true});
    emit(
        &mut world,
        1,
        true,
        timeline(json!([said(), thought]), state),
    );
    assert!(!has(&world, "tile.c.chat.status"), "{}", world.screen());
    assert_eq!(
        named(&world, &format!("{BAR}.says")).as_deref(),
        Some("attn ran into a problem")
    );
    assert!(offers(&world, BAR).is_empty());
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest(), "a failed chat stands still");
}

fn refused_offers(world: &World) -> Vec<String> {
    offers(world, PRESS_BAR)
}

#[test]
fn refused_stop_shows_bar_and_clears_on_dismiss_esc_or_next_action() {
    let daemon = with_two_providers("ready");
    daemon.on("chat_stop", |_| refused("studio is unreachable"));
    daemon.on("chat_send", |_| talked());
    let mut world = start_as(daemon, chat_session(None));
    let mut working = on_north();
    (working["status"], working["since"]) = (json!("working"), json!(1000));
    emit(
        &mut world,
        1,
        true,
        timeline(json!([said()]), working.clone()),
    );

    click(&mut world, "tile.c.chat.stop");
    assert_eq!(
        named(&world, &format!("{PRESS_BAR}.says")).as_deref(),
        Some("Could not stop"),
        "{}",
        world.screen()
    );
    assert_eq!(refused_offers(&world), ["Details"]);
    assert!(
        !world
            .screen()
            .to_string()
            .contains("Could not stop the chat"),
        "corner toast must not show: {}",
        world.screen()
    );
    assert!(
        !has(&world, &format!("{PRESS_BAR}.error")),
        "details start closed"
    );
    click(&mut world, &format!("{PRESS_BAR}.details"));
    assert_eq!(
        named(&world, &format!("{PRESS_BAR}.details")).as_deref(),
        Some("Hide details")
    );
    assert_eq!(
        named(&world, &format!("{PRESS_BAR}.error")).as_deref(),
        Some("studio is unreachable")
    );
    assert_eq!(
        named(&world, "tile.c.chat.stop").as_deref(),
        Some("Stop"),
        "Stop stays clickable after refusal"
    );
    let red_marks = world
        .screen()
        .all(Target::role("button"))
        .into_iter()
        .filter(|n| {
            n.key.as_deref().is_some_and(|k| k.starts_with("sidebar."))
                && [&n.name, &n.value]
                    .into_iter()
                    .flatten()
                    .any(|s| s.contains("failed"))
        })
        .count();
    assert_eq!(
        red_marks, 0,
        "immediate press refusal does not mark logo red"
    );

    let stops_before = world.daemon.sent_of("chat_stop").len();
    click(&mut world, COMPOSER);
    press(&mut world, Key::Escape);
    assert_eq!(world.daemon.sent_of("chat_stop").len(), stops_before + 1);
    assert!(has(&world, PRESS_BAR));

    click(&mut world, &format!("{PRESS_BAR}.dismiss"));
    assert!(!has(&world, PRESS_BAR), "{}", world.screen());
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));

    click(&mut world, "tile.c.chat.stop");
    assert!(has(&world, PRESS_BAR));
    emit(&mut world, 2, true, timeline(json!([said()]), on_north()));
    world.advance(Duration::from_secs(2));
    assert!(
        world.runtime_is_at_rest(),
        "idle chat with press-failure bar must not repaint"
    );
    click(&mut world, COMPOSER);
    press(&mut world, Key::Escape);
    assert!(!has(&world, PRESS_BAR), "{}", world.screen());

    emit(&mut world, 3, true, timeline(json!([said()]), working));
    click(&mut world, "tile.c.chat.stop");
    assert!(has(&world, PRESS_BAR));
    world.gesture(|app| {
        app.click(Target::key(COMPOSER));
        app.type_text("go on");
    });
    world.settle();
    press(&mut world, Key::Enter);
    assert!(!has(&world, PRESS_BAR), "{}", world.screen());
}

#[test]
fn refused_compact_stacks_under_standing_failure_bar_and_keeps_card_steps() {
    let daemon = with_two_providers("ready");
    daemon.on("chat_send", |_| refused("disk full"));
    daemon.on(
        "chat_dismiss_failure",
        |_| json!({"event": "chat_result", "success": true}),
    );
    let mut world = start_as(daemon, failed_session("context_full"));
    let end = ended(told(
        "context_full",
        json!({"details": "Prompt is too long"}),
    ));
    emit(
        &mut world,
        1,
        true,
        timeline(json!(long_chat(end)), on_north()),
    );
    wheel(&mut world, 5000.0);
    assert!(
        has(&world, BAR),
        "standing failure bar visible when scrolled up"
    );

    click(&mut world, &format!("{BAR}.compact"));
    assert_eq!(
        named(&world, &format!("{BAR}.says")).as_deref(),
        Some("This chat is too long for the model")
    );
    assert_eq!(
        named(&world, &format!("{PRESS_BAR}.says")).as_deref(),
        Some("Could not compact")
    );
    assert_eq!(refused_offers(&world), ["Details"]);
    click(&mut world, &format!("{PRESS_BAR}.details"));
    assert_eq!(
        named(&world, &format!("{PRESS_BAR}.error")).as_deref(),
        Some("disk full")
    );

    click(&mut world, COMPOSER);
    press(&mut world, Key::Escape);
    assert!(!has(&world, PRESS_BAR), "{}", world.screen());
    assert!(has(&world, BAR), "{}", world.screen());
    assert_eq!(dismissed(&world), 0);

    press(&mut world, Key::Escape);
    assert_eq!(dismissed(&world), 1);
}

#[test]
fn refused_send_returns_words_shows_bar_and_stays_on_its_own_chat() {
    let daemon = Daemon::scripted();
    daemon.on("chat_send", |_| refused("effort unknown"));
    let mut world = two_chats(daemon);
    emit(&mut world, 1, true, timeline(json!([]), idle()));
    let second_courier = format!("wire-client/{OTHER_SESSION}");
    world
        .daemon
        .deliver(&second_courier, 1, true, &timeline(json!([]), idle()));
    world.settle();

    world.gesture(|app| {
        app.click(Target::key(COMPOSER));
        app.type_text("check the logs");
    });
    world.settle();
    press(&mut world, Key::Enter);

    assert_eq!(
        named(&world, &format!("{PRESS_BAR}.says")).as_deref(),
        Some("Could not send"),
        "{}",
        world.screen()
    );
    click(&mut world, &format!("{PRESS_BAR}.details"));
    assert_eq!(
        named(&world, &format!("{PRESS_BAR}.error")).as_deref(),
        Some("effort unknown")
    );
    assert_eq!(
        world
            .screen()
            .find(Target::key(COMPOSER))
            .and_then(|n| n.value)
            .as_deref(),
        Some("check the logs"),
        "refused words return to the composer"
    );
    assert!(
        !has(&world, "tile.c2.chat.refused"),
        "bar belongs only to its own chat: {}",
        world.screen()
    );
}

#[test]
fn refused_continue_approve_dismiss_and_go_back_use_settled_bar_sentences() {
    let daemon = with_two_providers("ready");
    daemon.on("chat_continue", |_| refused("agent host down"));
    daemon.on("chat_dismiss_failure", |_| refused("log locked"));
    daemon.on("chat_approve", |_| refused("call expired"));
    let mut world = start_as(daemon, chat_session(None));

    let interrupted_end = json!({
        "_tag": "end", "id": "end", "entry": 2, "outcome": "interrupted", "harness": "codex"
    });
    emit(
        &mut world,
        1,
        true,
        timeline(json!([said(), interrupted_end]), on_north()),
    );
    click(&mut world, "tile.c.chat.continue");
    assert_eq!(
        named(&world, &format!("{PRESS_BAR}.says")).as_deref(),
        Some("Could not continue")
    );

    world.daemon.emit(SessionStateChangedMessage {
        session: failed_session("agent_exited"),
        ..SessionStateChangedMessage::new()
    });
    world.settle();
    emit(
        &mut world,
        2,
        true,
        timeline(
            json!([said(), ended(told("agent_exited", json!({})))]),
            on_north(),
        ),
    );
    click(&mut world, &format!("{CARD}.dismiss"));
    assert_eq!(
        named(&world, &format!("{PRESS_BAR}.says")).as_deref(),
        Some("Could not close this card")
    );

    world.daemon.emit(SessionStateChangedMessage {
        session: chat_session(None),
        ..SessionStateChangedMessage::new()
    });
    world.settle();
    let waiting_call = json!({
        "_tag": "call",
        "id": "call-1",
        "entry": 4,
        "kind": "execute",
        "name": "Bash",
        "subject": "rm -rf /tmp/x",
        "summary": "Run rm -rf /tmp/x?",
        "status": "running",
        "approval": {"state": "waiting"}
    });
    let mut working = on_north();
    (working["status"], working["since"]) = (json!("working"), json!(1000));
    emit(
        &mut world,
        3,
        true,
        timeline(json!([said(), waiting_call]), working),
    );
    click(&mut world, "tile.c.chat.card.now");
    assert_eq!(
        named(&world, &format!("{PRESS_BAR}.says")).as_deref(),
        Some("Could not send your answer"),
        "{}",
        world.screen()
    );

    let stay_notice = json!({
        "_tag": "notice",
        "id": "stay/in-1",
        "entry": 5,
        "event": "interrupted",
        "text": "The chat did not go on from there: agent did not end"
    });
    emit(
        &mut world,
        4,
        true,
        timeline(json!([said(), stay_notice]), on_north()),
    );
    assert!(
        !says(&world, "The chat did not go on from there"),
        "stay/ notice must not duplicate as a timeline row: {}",
        world.screen()
    );
}

#[test]
fn stopping_state_counts_in_quiet_colour_disables_stop_and_hides_interrupted_until_stopped() {
    let daemon = with_two_providers("ready");
    let mut world = start_as(daemon, chat_session(None));
    let now = attn_testkit::WALL_START_MS + world.now().as_millis() as i64;
    let mut stopping = on_north();
    stopping["status"] = json!("working");
    stopping["since"] = json!(now - 12_000);
    stopping["stoppingSince"] = json!(now - 4_000);
    let stop_notice = json!({
        "_tag": "notice",
        "id": "stop/req-1",
        "entry": 2,
        "event": "interrupted",
        "requestId": "req-1",
        "text": "Ada interrupted"
    });
    emit(
        &mut world,
        1,
        true,
        timeline(json!([said(), stop_notice.clone()]), stopping),
    );

    assert_eq!(
        named(&world, "tile.c.chat.status").as_deref(),
        Some("Stopping for 4s"),
        "{}",
        world.screen()
    );
    assert!(
        !says(&world, "Ada interrupted"),
        "interrupted line must stay hidden while stopping: {}",
        world.screen()
    );
    let stop_btn = world
        .screen()
        .find(Target::key("tile.c.chat.stop"))
        .expect("stop button missing");
    assert_eq!(stop_btn.name.as_deref(), Some("Stopping"));
    assert!(stop_btn.is("disabled"), "Stopping button must be disabled");

    click(&mut world, COMPOSER);
    press(&mut world, Key::Escape);
    assert!(world.daemon.sent_of("chat_stop").is_empty());

    world.advance(Duration::from_secs(2));
    assert_eq!(
        named(&world, "tile.c.chat.status").as_deref(),
        Some("Stopping for 6s"),
        "{}",
        world.screen()
    );

    let second_stop = json!({
        "_tag": "notice",
        "id": "stop/req-2",
        "entry": 3,
        "event": "interrupted",
        "requestId": "req-2",
        "text": "Ada interrupted"
    });
    let interrupted_end = json!({
        "_tag": "end",
        "id": "end",
        "entry": 4,
        "outcome": "interrupted",
        "harness": "codex"
    });
    emit(
        &mut world,
        2,
        true,
        timeline(
            json!([said(), stop_notice.clone(), second_stop, interrupted_end]),
            on_north(),
        ),
    );
    assert!(!has(&world, "tile.c.chat.status"));
    assert_eq!(
        world
            .screen()
            .to_string()
            .matches("Ada interrupted")
            .count(),
        1,
        "two stops in one run must show interrupted once: {}",
        world.screen()
    );
    let failed_end = json!({
        "_tag": "end",
        "id": "end-fail",
        "entry": 5,
        "outcome": "failed",
        "harness": "codex",
        "failure": told("agent_exited", json!({}))
    });
    emit(
        &mut world,
        3,
        true,
        timeline(json!([said(), stop_notice, failed_end]), on_north()),
    );
    assert!(
        !says(&world, "Ada interrupted"),
        "interrupted line must stay hidden when the run ends failed: {}",
        world.screen()
    );
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest(), "idle chat must not repaint");
}

#[test]
fn typed_slash_compact_refusal_says_could_not_compact_and_clears_on_reconnect() {
    let daemon = with_two_providers("ready");
    daemon.on("chat_send", |_| refused("agent host down"));
    let mut world = start_as(daemon, chat_session(None));
    emit(&mut world, 1, true, timeline(json!([]), on_north()));

    world.gesture(|app| {
        app.click(Target::key(COMPOSER));
        app.type_text("/compact");
        app.press("enter");
    });
    world.settle();
    assert_eq!(
        named(&world, &format!("{PRESS_BAR}.says")).as_deref(),
        Some("Could not compact"),
        "{}",
        world.screen()
    );

    world.daemon.disconnect();
    world.settle();
    assert!(
        !has(&world, PRESS_BAR),
        "press bar must clear on disconnect/restart: {}",
        world.screen()
    );
}

#[test]
fn refused_send_that_opens_setup_shows_no_duplicate_press_bar_and_rule_revoke_uses_bar() {
    let daemon = with_north("ready", signed_out());
    let rule = json!({
        "id": "rule-1",
        "tool": "Bash",
        "pattern": "make test",
        "scope": "session",
        "made_in": "sess-chat",
        "made_at": "2026-12-20T10:00:00Z"
    });
    let listed = rule.clone();
    daemon.on("approval_rules", move |r| {
        json!({"event": "chat_result", "request_id": r["request_id"], "success": true, "rules": [listed]})
    });
    daemon.on("approval_rule_revoke", |_| refused("rule store read-only"));
    daemon.on("chat_send", |_| {
        json!({
            "event": "chat_result",
            "success": false,
            "error": "not signed in",
            "failure": {"kind": "signed_out", "details": "not signed in"}
        })
    });
    let mut world = start_as(daemon, chat_session(None));
    let answered_call = json!({
        "_tag": "call",
        "id": "c1",
        "entry": 2,
        "kind": "execute",
        "name": "Bash",
        "subject": "make test",
        "status": "done",
        "approval": {"state": "allowed", "choice": "session", "rule": rule}
    });
    emit(
        &mut world,
        1,
        true,
        timeline(json!([said(), answered_call]), on_north()),
    );

    click(&mut world, "tile.c.chat.revoke.c1");
    assert_eq!(
        named(&world, &format!("{PRESS_BAR}.says")).as_deref(),
        Some("Could not revoke the rule"),
        "{}",
        world.screen()
    );
    click(&mut world, &format!("{PRESS_BAR}.details"));
    assert_eq!(
        named(&world, &format!("{PRESS_BAR}.error")).as_deref(),
        Some("rule store read-only"),
        "{}",
        world.screen()
    );

    world.gesture(|app| {
        app.click(Target::key(COMPOSER));
        app.type_text("hello");
        app.press("enter");
    });
    world.settle();
    assert!(
        has(&world, "settings.route-picker"),
        "signed_out refusal should open setup/picker: {}",
        world.screen()
    );
    assert!(
        !has(&world, PRESS_BAR),
        "refused send that already opens setup must not also show press bar: {}",
        world.screen()
    );
}

#[test]
fn answered_turn_boundary_keeps_prior_interrupted_row_across_working_and_failed_runs() {
    let mut world = start_as(with_two_providers("ready"), chat_session(None));
    let stop1 = json!({
        "_tag": "notice",
        "id": "stop/req-1",
        "entry": 2,
        "event": "interrupted",
        "requestId": "req-1",
        "text": "Ada interrupted"
    });
    let turn1 = json!({
        "_tag": "turn",
        "id": "end-1",
        "entry": 3,
        "at": 2000,
        "ms": 50
    });
    let mut working = on_north();
    (working["status"], working["since"]) = (json!("working"), json!(3000));
    emit(
        &mut world,
        1,
        true,
        timeline(
            json!([
                said(),
                stop1.clone(),
                turn1.clone(),
                json!({"_tag": "user", "id": "u2", "entry": 4, "text": "next"})
            ]),
            working,
        ),
    );
    assert!(
        says(&world, "Ada interrupted"),
        "answered turn boundary must keep run 1 interrupted row while run 2 works: {}",
        world.screen()
    );

    let failed2 = json!({
        "_tag": "end",
        "id": "end-2",
        "entry": 5,
        "outcome": "failed",
        "harness": "codex",
        "failure": told("agent_exited", json!({}))
    });
    emit(
        &mut world,
        2,
        true,
        timeline(
            json!([
                said(),
                stop1,
                turn1,
                json!({"_tag": "user", "id": "u2", "entry": 4, "text": "next"}),
                failed2
            ]),
            on_north(),
        ),
    );
    assert!(
        says(&world, "Ada interrupted"),
        "answered turn boundary must keep run 1 interrupted row after run 2 fails: {}",
        world.screen()
    );
}

#[test]
fn popped_out_chat_window_clears_press_bar_on_disconnect() {
    let daemon = with_two_providers("ready");
    daemon.on("chat_send", |_| refused("agent host down"));
    let mut world = start_as(daemon, chat_session(None));
    emit(&mut world, 1, true, timeline(json!([]), on_north()));

    let mut popped = pane("c");
    popped["window"] = json!({"x": 60.0, "y": 60.0, "width": 900.0, "height": 700.0});
    arrange(&mut world, split(vec![pane("a"), popped]), 2);
    let window = world.tile_windows()[0].key.clone();

    world.tile_gesture(&window, |app| {
        app.click(Target::key(COMPOSER));
        app.type_text("hello");
        app.press("enter");
    });
    world.settle();
    assert_eq!(
        world
            .tile_screen(&window)
            .find(Target::key(format!("{PRESS_BAR}.says")))
            .and_then(|n| n.name)
            .as_deref(),
        Some("Could not send"),
        "{}",
        world.tile_screen(&window)
    );

    world.daemon.disconnect();
    world.settle();
    assert!(
        world
            .tile_screen(&window)
            .find(Target::key(PRESS_BAR))
            .is_none(),
        "popped-out chat window must clear press bar on disconnect: {}",
        world.tile_screen(&window)
    );
}

#[test]
fn failed_compact_moves_reason_to_standing_context_full_details_and_keeps_it_without_card() {
    let why = "Not enough room to write a summary";
    let compaction_notice = json!({
        "_tag": "notice",
        "id": "compact-fail",
        "entry": 91,
        "event": "compaction_failed",
        "text": format!("Compaction failed: {why}"),
        "reason": why,
    });
    let rewritten_notice = json!({
        "_tag": "notice",
        "id": "compact-fail-rewritten",
        "entry": 92,
        "event": "compaction_failed",
        "text": "Unrelated display line without the prefix",
        "reason": why,
    });
    let mut world = start_as(with_two_providers("ready"), failed_session("context_full"));
    let end = ended(told(
        "context_full",
        json!({"details": "Prompt is too long"}),
    ));
    emit(
        &mut world,
        1,
        true,
        timeline(json!([said(), end, rewritten_notice]), on_north()),
    );
    assert!(
        says(&world, "Compaction failed") && !says(&world, why),
        "divider should say only Compaction failed while card stands: {}",
        world.screen()
    );
    assert!(has(&world, &format!("{CARD}.compact")));
    click(&mut world, &format!("{CARD}.details"));
    assert_eq!(
        named(&world, &format!("{CARD}.error")).as_deref(),
        Some(why),
        "standing context_full Details should show compaction failure reason: {}",
        world.screen()
    );

    let mut healthy = start_as(
        with_two_providers("ready"),
        Session {
            state: attn_protocol::SessionState::Idle,
            ..Default::default()
        },
    );
    emit(
        &mut healthy,
        1,
        true,
        timeline(json!([said(), compaction_notice]), on_north()),
    );
    assert!(
        says(&healthy, &format!("Compaction failed: {why}")),
        "without a standing card, compaction_failed line keeps its reason: {}",
        healthy.screen()
    );
}

#[test]
fn pick_failure_shows_bar_marks_sidebar_dismisses_with_pick_target_and_stays_at_rest() {
    for (kind, sentence) in [
        ("switch_failed", "Could not switch the model"),
        ("mode_failed", "Could not change the mode"),
        ("future_pick_kind", "Something went wrong"),
    ] {
        let mut session = chat_session(None);
        session.state = attn_protocol::SessionState::Idle;
        session.pick_failure = Some(attn_protocol::ChatFailureKind::from_wire(kind));
        let mut world = start_as(with_two_providers("ready"), session);
        let mut state = on_north();
        state["pick_failure"] = failure(kind, "", "provider rejected pick");
        emit(&mut world, 1, true, timeline(json!([said()]), state));

        let sidebar_failed = (world.screen().all(Target::role("button")).into_iter())
            .filter(|n| n.key.as_deref().is_some_and(|k| k.starts_with("sidebar.")))
            .filter(|n| {
                [&n.name, &n.value]
                    .into_iter()
                    .flatten()
                    .any(|s| s.contains("failed"))
            })
            .count();
        assert_eq!(sidebar_failed, 1, "{kind}: {}", world.screen());
        assert_eq!(
            named(&world, &format!("{PICK_BAR}.says")).as_deref(),
            Some(sentence),
            "{kind}: {}",
            world.screen()
        );
        assert!(!has(&world, &format!("{PICK_BAR}.error")));
        click(&mut world, &format!("{PICK_BAR}.details"));
        assert_eq!(
            named(&world, &format!("{PICK_BAR}.error")).as_deref(),
            Some("provider rejected pick"),
            "{kind}: {}",
            world.screen()
        );
        world.advance(Duration::from_secs(1));
        assert!(world.runtime_is_at_rest(), "{kind}: bar must not repaint");

        click(&mut world, &format!("{PICK_BAR}.dismiss"));
        let sent = world.daemon.sent_of("chat_dismiss_failure");
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0]["target"], "pick", "{sent:?}");
    }
}

#[test]
fn pick_failure_stands_beside_run_failure_card_and_working_chat_with_esc_priority() {
    let mut session = failed_session("context_full");
    session.pick_failure = Some(attn_protocol::ChatFailureKind::SwitchFailed);
    let mut world = start_as(with_two_providers("ready"), session);
    let end = ended(told(
        "context_full",
        json!({"details": "Prompt is too long"}),
    ));
    let mut state = on_north();
    state["pick_failure"] = failure("switch_failed", "", "model unavailable");
    emit(&mut world, 1, true, timeline(json!([said(), end]), state));

    assert!(
        has(&world, &format!("{CARD}.card")) && has(&world, &format!("{CARD}.compact")),
        "run failure card must stay unfolded beside pick failure bar: {}",
        world.screen()
    );
    assert_eq!(
        named(&world, &format!("{PICK_BAR}.says")).as_deref(),
        Some("Could not switch the model"),
        "{}",
        world.screen()
    );

    click(&mut world, COMPOSER);
    press(&mut world, Key::Escape);
    let sent = world.daemon.sent_of("chat_dismiss_failure");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        sent[0]["target"], "pick",
        "first Esc closes pick_failure: {sent:?}"
    );

    let end = ended(told(
        "context_full",
        json!({"details": "Prompt is too long"}),
    ));
    emit(
        &mut world,
        2,
        true,
        timeline(json!([said(), end]), on_north()),
    );
    press(&mut world, Key::Escape);
    let sent = world.daemon.sent_of("chat_dismiss_failure");
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(
        sent[1].get("target").is_none() || sent[1]["target"].is_null(),
        "second Esc closes run failure: {sent:?}"
    );

    let mut working_state = on_north();
    working_state["status"] = json!("working");
    working_state["since"] = json!(1_700_000_000_000i64);
    working_state["pick_failure"] = failure("mode_failed", "", "mode denied mid-turn");
    emit(
        &mut world,
        3,
        true,
        timeline(json!([said()]), working_state),
    );
    assert_eq!(
        named(&world, &format!("{PICK_BAR}.says")).as_deref(),
        Some("Could not change the mode"),
        "pick_failure bar must show while working: {}",
        world.screen()
    );
    click(&mut world, &format!("{PICK_BAR}.dismiss"));
    let sent = world.daemon.sent_of("chat_dismiss_failure");
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert_eq!(sent[2]["target"], "pick", "{sent:?}");
}

#[test]
fn accepted_switch_that_fails_shows_one_pick_bar_and_dismisses_on_one_esc() {
    let why = "Codex still has this chat. The switch to OpenCode failed: host offline";
    let daemon = with_two_providers("ready");
    daemon.on("chat_model", |_| talked());
    let mut world = start_as(daemon, chat_session(None));
    emit(&mut world, 1, true, timeline(json!([said()]), on_north()));

    click(&mut world, COMPOSER);
    press_chord(&mut world, "mod+shift+m");
    press(&mut world, Key::Down);
    press(&mut world, Key::Enter);
    assert_eq!(world.daemon.sent_of("chat_model").len(), 1);
    assert!(!has(&world, PRESS_BAR), "{}", world.screen());

    let mut state = on_north();
    state["pick_failure"] = failure("switch_failed", "", why);
    emit(&mut world, 2, true, timeline(json!([said()]), state));

    assert!(
        has(&world, &format!("{PICK_BAR}.says")),
        "pick_failure bar must show: {}",
        world.screen()
    );
    assert!(
        !has(&world, PRESS_BAR),
        "accepted switch failure must show only pick_bar: {}",
        world.screen()
    );

    click(&mut world, COMPOSER);
    press(&mut world, Key::Escape);
    let sent = world.daemon.sent_of("chat_dismiss_failure");
    assert_eq!(
        sent.len(),
        1,
        "one Esc must dismiss the single visible bar: {sent:?}"
    );
    assert_eq!(sent[0]["target"], "pick", "{sent:?}");
}

#[test]
fn folded_working_chat_stays_at_rest_until_shown() {
    let mut stack = below(pane("c"), pane("d"));
    stack["children"][0]["accordion"] = true.into();
    let tree_json = stack.to_string();
    let mut unfolded = None;
    let mut world = two_chats_with(Daemon::scripted(), |mut state| {
        let desktop = &mut state.desktops.as_mut().unwrap()[0];
        desktop.tree_json = tree_json.clone();
        desktop.active_pane_id = "c".into();
        let mut next = desktop.clone();
        next.active_pane_id = "d".into();
        next.revision += 1;
        unfolded = Some((state.profiles.as_ref().unwrap()[0].clone(), next));
        state
    });

    let working = json!({
        "status": "working",
        "since": 1_700_000_000_000i64,
        "model": {"harness": "opencode", "model": "north/model-a"},
        "permissions": {"mode": "yolo", "offered": ["yolo"]},
    });
    world.daemon.deliver(
        "wire-client/sess-chat-2",
        2,
        true,
        &timeline(json!([said()]), working),
    );
    world.settle();
    assert!(
        world.runtime_is_at_rest(),
        "working chat folded in an accordion stack must not schedule 1 Hz ticks"
    );

    let (profile, desktop) = unfolded.unwrap();
    world
        .daemon
        .emit(attn_protocol::ProfileArrangementChangedMessage {
            profile,
            desktops: vec![desktop],
            ..attn_protocol::ProfileArrangementChangedMessage::new()
        });
    world.settle();
    assert!(
        !world.runtime_is_at_rest(),
        "unfolding the working chat must resume the elapsed-time tick"
    );
}

fn toggle_focus(world: &mut World) {
    let ev = match Keymap::from_setting(None, attn_testkit::platform())
        .binding(&Action::TerminalToggleMaximize)
    {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("TerminalToggleMaximize has no single chord: {other:?}"),
    };
    world.gesture(|app| app.key(ev));
    world.settle();
}

#[test]
fn locally_revealed_working_chat_shows_elapsed_time_and_ticks() {
    let working = json!({
        "status": "working",
        "since": attn_testkit::WALL_START_MS,
        "model": {"harness": "opencode", "model": "north/model-a"},
        "permissions": {"mode": "yolo", "offered": ["yolo"]},
    });

    let mut focus_world = two_chats(Daemon::scripted());
    toggle_focus(&mut focus_world);
    focus_world.daemon.deliver(
        "wire-client/sess-chat-2",
        2,
        true,
        &timeline(json!([said()]), working.clone()),
    );
    focus_world.settle();
    assert!(
        focus_world.runtime_rests_for(Duration::from_secs(30)),
        "hidden working chat in Focus Mode must not wake for 30s"
    );
    focus_world.advance(Duration::from_secs(30));
    assert!(
        focus_world.runtime_is_at_rest(),
        "hidden working chat must remain at rest after 30s"
    );
    toggle_focus(&mut focus_world);
    assert_eq!(
        named(&focus_world, "tile.d.chat.status").as_deref(),
        Some("Working for 30s"),
        "exiting Focus Mode must show 30s immediately: {}",
        focus_world.screen()
    );
    focus_world.advance(Duration::from_secs(2));
    assert_eq!(
        named(&focus_world, "tile.d.chat.status").as_deref(),
        Some("Working for 32s"),
        "revealed working chat must keep ticking: {}",
        focus_world.screen()
    );

    let mut resize_world = two_chats(Daemon::scripted());
    resize_world.resize((500.0, 900.0));
    resize_world.daemon.deliver(
        "wire-client/sess-chat-2",
        2,
        true,
        &timeline(json!([said()]), working),
    );
    resize_world.settle();
    assert!(
        resize_world.runtime_rests_for(Duration::from_secs(30)),
        "shelved working chat must not wake for 30s"
    );
    resize_world.advance(Duration::from_secs(30));
    assert!(
        resize_world.runtime_is_at_rest(),
        "shelved working chat must remain at rest after 30s"
    );
    resize_world.resize((1600.0, 900.0));
    assert_eq!(
        named(&resize_world, "tile.d.chat.status").as_deref(),
        Some("Working for 30s"),
        "widening from shelf must show 30s immediately: {}",
        resize_world.screen()
    );
    resize_world.advance(Duration::from_secs(2));
    assert_eq!(
        named(&resize_world, "tile.d.chat.status").as_deref(),
        Some("Working for 32s"),
        "widened working chat must keep ticking: {}",
        resize_world.screen()
    );
}

#[test]
fn what_went_wrong_in_a_chat_is_said_in_the_error_ink_in_a_dark_and_a_light_theme() {
    let why = "provider rejected the request";
    for dark in [true, false] {
        let mut session = chat_session(None);
        session.state = attn_protocol::SessionState::Idle;
        session.failure = Some(attn_protocol::ChatFailureKind::Unknown);
        let mut world = start_with(with_two_providers("ready"), session, |state| {
            themed(state, dark)
        });
        world.open_desktop();
        let end = json!({"_tag": "end", "id": "end", "entry": 3, "outcome": "failed",
                         "failure": failure("unknown", "", why)});
        let refused_mode = json!({"_tag": "notice", "id": "mode/failed/2", "entry": 2, "event": "info",
                                  "text": "The mode stays as it was", "failed": true});
        let mut state = on_north();
        state["pick_failure"] = failure("mode_failed", "", "the agent refused it");
        emit(
            &mut world,
            1,
            true,
            timeline(json!([said(), refused_mode, end]), state),
        );
        click(&mut world, &format!("{CARD}.details"));
        click(&mut world, &format!("{PICK_BAR}.details"));
        in_error_ink(
            &world,
            &[
                "The mode stays as it was",
                "Something went wrong",
                why,
                "Could not change the mode",
                "the agent refused it",
            ],
            dark,
        );
    }
}
