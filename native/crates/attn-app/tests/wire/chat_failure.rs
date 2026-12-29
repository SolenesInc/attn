use std::time::Duration;

use attn_protocol::{
    ChatConnection, ChatPayer, ChatProvider, ChatProvidersResultMessage, HarnessModel,
    HarnessModelsResultMessage, Session, SessionStateChangedMessage,
};
use attn_testkit::{Daemon, Target, World, message};
use rune::Key;
use serde_json::{Value, json};

use super::chat_sign_in::with_opencode;
use super::chat_tile::{
    chat_session, emit, failure, idle, press, press_chord, start_as, talked, timeline,
};

const CARD: &str = "tile.c.chat.failed.end";
const BAR: &str = "tile.c.chat.failure";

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

/// What the person can press on the card or the bar, in order.
fn offers(world: &World, under: &str) -> Vec<String> {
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
        .collect()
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
            access: "supported".into(),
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
                status: status.into(),
                sign_in: vec!["terminal".into()],
                connections: Some(vec![north.clone(), connection("south", "South")]),
                can_install: Some(true),
                ..ChatProvider::default()
            }),
            ..ChatProvidersResultMessage::new()
        })
    });
    daemon.on("chat_continue", |_| talked());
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
        state: "idle".into(),
        failure: Some(kind.into()),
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
            vec!["Choose another model", "Retry"],
        ),
        (
            "ready",
            told("rate_limited", json!({})),
            "Usage limit reached",
            vec!["Choose another model", "Retry"],
        ),
        (
            "ready",
            told("rate_limited", json!({"limit": "Weekly limit"})),
            "Weekly limit reached",
            vec!["Choose another model", "Retry"],
        ),
        (
            "ready",
            told(
                "rate_limited",
                json!({"limit": "Weekly limit", "resets_at": now}),
            ),
            "Weekly limit reached until ",
            vec!["Choose another model", "Retry"],
        ),
        (
            "ready",
            told("overloaded", json!({})),
            "The provider is unavailable right now",
            vec!["Retry", "Choose another model"],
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
            vec!["Retry", "Hide details"],
        ),
        (
            "ready",
            told("not_started", json!({})),
            "Agent did not start",
            vec!["Retry", "Hide details"],
        ),
        (
            "not_installed",
            told("not_started", json!({})),
            "Agent did not start",
            vec!["Install", "Retry", "Hide details"],
        ),
        (
            "ready",
            told("attn_failed", json!({})),
            "attn ran into a problem",
            vec!["Retry", "Hide details"],
        ),
        (
            "ready",
            told("storage_failed", json!({})),
            "attn could not read or save this chat",
            vec!["Retry", "Hide details"],
        ),
        (
            "ready",
            told("a_kind_from_later", json!({})),
            "Something went wrong",
            vec!["Retry", "Hide details"],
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
            vec!["Retry"],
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
        ("signed_out", vec!["Sign in"]),
        ("ready", vec!["Retry"]),
        ("unconfirmed", vec!["Retry", "Sign in"]),
    ] {
        let daemon = with_opencode(Daemon::scripted());
        daemon.on("chat_providers", move |_| {
            super::chat_sign_in::providers(status)
        });
        let mut world = start_as(daemon, failed_session("signed_out"));
        let rows = json!([said(), ended(told("signed_out", json!({})))]);
        emit(&mut world, 1, true, timeline(rows, on_north()));
        assert_eq!(
            named(&world, &format!("{CARD}.title")).as_deref(),
            Some("You are not signed in")
        );
        assert_eq!(offers(&world, CARD), steps, "{status}");
    }
}

#[test]
fn a_chat_with_no_model_says_to_choose_one() {
    let mut world = start_as(
        with_two_providers("ready"),
        failed_session("model_not_offered"),
    );
    let end = ended(failure(
        "model_not_offered",
        "",
        "Choose a model for this chat",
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
        named(&world, &format!("{CARD}.title")).as_deref(),
        Some("Choose a model for this chat"),
        "the model picked since is not the one that failed"
    );
    assert_eq!(offers(&world, CARD), ["Retry", "Choose another model"]);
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
    for (n, (state, steps)) in [
        (on_north(), vec!["Sign in"]),
        (on("north/model-c"), vec!["Sign in"]),
        (
            on("south/model-b"),
            vec!["Send", "Choose another model", "Details"],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        emit(
            &mut world,
            n as i64 + 1,
            true,
            timeline(rows.clone(), state),
        );
        let sentence = if n == 2 {
            "south/model-b answers next"
        } else {
            "Your sign-in has ended"
        };
        assert_eq!(title(&world).as_deref(), Some(sentence));
        assert_eq!(offers(&world, CARD), steps, "after {n} picks");
    }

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
    assert_eq!(title(&world).as_deref(), Some("Your sign-in has ended"));
    assert_eq!(offers(&world, CARD), ["Retry"]);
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
        assert_eq!(offers(&world, BAR), ["Retry"]);
        assert!(
            !has(&world, &format!("{CARD}.retry")),
            "one place has the way on: {}",
            world.screen()
        );
    }
}

#[test]
fn a_chat_whose_agent_lost_its_conversation_goes_on_with_retry() {
    let mut world = start_as(with_two_providers("ready"), failed_session("not_started"));
    let reset =
        json!({"_tag": "notice", "id": "n", "entry": 91, "event": "reset", "text": "Starts anew"});
    let rows = json!([said(), ended(told("not_started", json!({}))), reset]);
    emit(&mut world, 1, true, timeline(rows, on_north()));
    assert_eq!(offers(&world, CARD), ["Retry", "Details"]);
}

#[test]
fn a_failure_out_of_sight_stands_above_the_composer_and_leaves_when_its_card_comes_back() {
    for (kind, sentence, steps) in [
        (
            "attn_failed",
            "attn ran into a problem",
            vec!["Details", "Retry"],
        ),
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
fn a_model_picked_after_the_failure_leaves_its_card_and_the_run_that_goes_on_takes_its_buttons() {
    let mut world = start_as(with_two_providers("ready"), failed_session("no_credit"));
    let picked =
        json!({"_tag": "notice", "id": "n", "entry": 91, "event": "model", "text": "Now on South"});
    let mut rows = vec![said(), ended(told("no_credit", json!({}))), picked];
    emit(
        &mut world,
        1,
        true,
        timeline(json!(rows), on("south/model-b")),
    );
    assert_eq!(
        offers(&world, CARD),
        ["Send", "Choose another model", "Details"]
    );
    assert_eq!(
        named(&world, &format!("{CARD}.title")).as_deref(),
        Some("south/model-b answers next")
    );

    rows.push(json!({"_tag": "user", "id": "u2", "entry": 92, "text": "And now?"}));
    emit(
        &mut world,
        2,
        true,
        timeline(json!(rows), json!({"status": "working", "since": 0})),
    );
    assert!(has(&world, &format!("{CARD}.card")));
    assert!(offers(&world, CARD).is_empty(), "{}", world.screen());
}

#[test]
fn a_chat_that_was_compacted_after_it_grew_too_long_goes_on_with_retry() {
    let mut world = start_as(with_two_providers("ready"), failed_session("context_full"));
    let mut rows = vec![ended(told("context_full", json!({"details": ""})))];
    emit(&mut world, 1, true, timeline(json!(rows), on_north()));
    press_chord(&mut world, "mod+enter");
    assert_eq!(world.daemon.sent_of("chat_send")[0]["text"], "/compact");
    assert!(world.daemon.sent_of("chat_continue").is_empty());

    rows.push(json!({"_tag": "notice", "id": "n", "entry": 91, "event": "compacted", "text": "Compacted"}));
    emit(&mut world, 2, true, timeline(json!(rows), on_north()));
    assert_eq!(offers(&world, CARD), ["Retry"]);
}

#[test]
fn a_chat_attn_cannot_store_shows_its_failure_and_what_waits_until_retry_sends_it() {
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
    assert_eq!(offers(&world, BAR), ["Retry"]);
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

    click(&mut world, &format!("{BAR}.retry"));
    assert_eq!(world.daemon.sent_of("chat_continue").len(), 1);

    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            state: "working".into(),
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
            state: "working".into(),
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
    assert_eq!(world.daemon.sent_of("chat_continue").len(), 1);

    world.daemon.emit(SessionStateChangedMessage {
        session: failed_session("no_credit"),
        ..SessionStateChangedMessage::new()
    });
    emit(
        &mut world,
        2,
        true,
        timeline(json!([ended(told("no_credit", json!({})))]), on_north()),
    );
    press_chord(&mut world, "mod+enter");
    assert_eq!(world.daemon.sent_of("chat_continue").len(), 1);
    assert!(
        has(&world, "settings.route-picker.filter"),
        "{}",
        world.screen()
    );
    press(&mut world, Key::Escape);
}

#[test]
fn retry_tries_the_agent_again_though_attn_last_heard_that_it_is_not_installed() {
    let mut world = start_as(
        with_two_providers("not_installed"),
        failed_session("not_started"),
    );
    let rows = json!([said(), ended(told("not_started", json!({})))]);
    emit(&mut world, 1, true, timeline(rows, on_north()));
    assert_eq!(offers(&world, CARD), ["Install", "Retry", "Details"]);
    let asked = world.daemon.sent_of("chat_providers").len();

    click(&mut world, &format!("{CARD}.retry"));
    assert_eq!(world.daemon.sent_of("chat_continue").len(), 1);
    let again = world.daemon.sent_of("chat_providers");
    assert_eq!(again.len(), asked + 1);
    assert_eq!(again[asked]["refresh"], true);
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
    assert_eq!(offers(&world, BAR), ["Retry"]);
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest(), "a failed chat stands still");
}
