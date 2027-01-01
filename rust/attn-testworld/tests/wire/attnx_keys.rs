use std::time::Duration;

use attn_protocol::{
    ChatConnection, ChatState, ConnectionsResult, DelegateAssignment, DelegateMessage,
    HarnessModelsMessage,
};
use attn_testworld::{App, CLAUDE, CODEX, World};
use jiff::tz::TimeZone;

use crate::connections::{OPEN_AI, OPEN_CODE, connections, enable_attnx, idle_attnx_chat};

const ANTHROPIC: &str = "attnx.anthropic_key";
const GO_MODEL: &str = "opencode-go/deepseek-v4.1-flash";
const BALANCE_MODEL: &str = "opencode/deepseek-v4.1-flash";
const WITH_GO: &str =
    "OpenCode accepted the key. It pays for OpenCode Go and, from your balance, for OpenCode.";
const WITHOUT_GO: &str = "OpenCode accepted the key. It has no Go subscription. OpenCode's models are paid from your balance, and only an answer shows if there is credit.";

fn connection(app: &App, id: &str) -> ChatConnection {
    let mut listed = connections(app).into_iter();
    listed.find(|c| c.id == id).unwrap()
}

fn attnx_chat_on(world: &World, app: &App, model: &str) -> String {
    let chat = world.spawn(app, "attnx", &world.path("shop"), |m| {
        m.kind = Some(attn_protocol::SessionKind::Chat);
        m.model = Some(model.into());
    });
    app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Idle)
        .id
        .into_inner()
}

fn runs_on(app: &App, chat: &str, model: &str) {
    let answer = format!("on {model} at default");
    app.say_to_chat(chat, "model");
    app.watch_chat(chat)
        .await_row(|row| row["_tag"] == "assistant" && row["text"] == *answer);
    app.await_session(chat, |s| s.state == attn_protocol::SessionState::Idle);
}

#[test]
fn attnx_checks_each_key_before_saving_and_opencode_answers_for_each_of_its_providers() {
    let mut world = World::with_attnx_providers();
    let app = enable_attnx(&mut world);
    for (name, id, key) in [
        ("OpenAI", "openai", OPEN_AI),
        ("Anthropic", "anthropic", ANTHROPIC),
        ("OpenCode", "opencode", OPEN_CODE),
    ] {
        for (value, why) in [
            (
                "wrong",
                format!("{name} refused this key: Invalid credential. Nothing is saved."),
            ),
            (
                "offline",
                format!(" cannot reach {name}. Nothing is saved."),
            ),
            (
                "regional",
                format!("{name} answered 403. Nothing is saved."),
            ),
        ] {
            let told = app.try_set(key, value);
            let error = told.error.unwrap_or_default();
            assert!(error.contains(&why), "{key} {value}: {error:?}");
            assert_ne!(connection(&app, id).key_set, Some(true), "{key} {value}");
        }
    }

    let told = app.try_set(OPEN_CODE, "balance");
    assert_eq!(told.notice.as_deref(), Some(WITHOUT_GO), "{:?}", told.error);
    assert_eq!(connection(&app, "opencode").state, "connected");
    assert!(app.try_set(OPEN_CODE, "wrong").error.is_some());
    let chat = attnx_chat_on(&world, &app, BALANCE_MODEL);
    runs_on(&app, &chat, BALANCE_MODEL);
    world.await_attnx_opened_with("OPENCODE_API_KEY=balance");
    app.pick_model(&chat, GO_MODEL);
    let refused = app.refused_words(&chat, "do not send");
    assert!(refused.contains("no Go subscription"), "{refused}");

    let told = app.try_set(OPEN_CODE, "subscribed");
    assert_eq!(told.notice.as_deref(), Some(WITH_GO), "{:?}", told.error);
    let limits = connection(&app, "opencode-go").limits.unwrap();
    let used: Vec<_> = limits.iter().map(|limit| limit.percent).collect();
    assert_eq!(used, [1, 14, 5]);
    assert!(connection(&app, "opencode").limits.is_none());
    runs_on(&app, &chat, GO_MODEL);
    world.await_attnx_opened_with("OPENCODE_API_KEY=subscribed");

    app.set(OPEN_CODE, "");
    let refused = app.refused_words(&chat, "do not send");
    assert!(refused.contains(OPEN_CODE), "{refused}");
}

#[test]
fn a_chat_shows_the_limits_of_opencode_go_while_go_pays_for_its_model_and_asks_again_after_five_minutes()
 {
    let mut world = World::with_attnx_providers();
    let app = enable_attnx(&mut world);
    app.set(OPEN_CODE, "subscribed");
    let used = |state: &ChatState| -> Vec<(String, Option<i64>, i64)> {
        let limits = state.limits.iter().flatten();
        limits
            .map(|limit| (limit.name.clone(), limit.minutes, limit.percent))
            .collect()
    };
    let go = |hours, week, month| {
        vec![
            ("5-hour".to_owned(), Some(300), hours),
            ("weekly".to_owned(), Some(10_080), week),
            ("monthly".to_owned(), Some(43_200), month),
        ]
    };
    let chat = attnx_chat_on(&world, &app, GO_MODEL);
    let mut watching = app.watch_chat(&chat);
    watching.await_state(|state| used(state) == go(1, 14, 5));
    app.pick_model(&chat, BALANCE_MODEL);
    watching.await_state(|state| used(state).is_empty());
    app.pick_model(&chat, GO_MODEL);
    watching.await_state(|state| used(state) == go(1, 14, 5));

    world.go_used([40, 20, 6]);
    world.advance(Duration::from_secs(5 * 60));
    runs_on(&app, &chat, GO_MODEL);
    watching.await_state(|state| used(state) == go(40, 20, 6));

    world.settle();
    world.fail_go_usage();
    world.restart();
    let app = world.app();
    runs_on(&app, &chat, GO_MODEL);
    world.settle();
    let state = app.chat_state(&chat);
    assert_eq!(
        used(&state),
        go(40, 20, 6),
        "a new daemon that could not ask keeps what the last one heard"
    );

    app.set(OPEN_CODE, "");
    let mut watching = app.watch_chat(&chat);
    watching.await_state(|state| used(state).is_empty());
}

#[test]
fn a_key_without_go_that_arrives_during_a_refresh_ends_opencode_go_at_once_and_refreshes_again() {
    let mut world = World::with_attnx_providers();
    let app = enable_attnx(&mut world);
    app.set(OPEN_AI, "sk-attnx");
    let chat = idle_attnx_chat(&world, &app);
    app.say_to_chat(chat.id.as_str(), "hello");
    let working = app.await_state_after(&chat, |s| s.state == attn_protocol::SessionState::Working);
    app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);
    app.set(OPEN_CODE, "subscribed");
    world.settle();

    let held = world.hold_next_usage_of("subscribed");
    app.send(&HarnessModelsMessage {
        harness: "attnx".into(),
        kind: attn_protocol::SessionKind::Chat,
        renew: Some(true),
        request_id: "renew".into(),
        ..HarnessModelsMessage::new()
    });
    held.await_asked();
    let state = app
        .watch_chat(chat.id.as_str())
        .await_state(|state| state.contextWindow.is_some());
    assert_eq!(state.compactThreshold, Some(272_000));
    let go = connection(&app, "opencode-go");
    assert_eq!(go.limits.map(|limits| limits.len()), Some(3));

    app.set(OPEN_CODE, "balance");
    let has_ended = || {
        let go = connection(&app, "opencode-go");
        assert_eq!((&*go.state, go.limits.is_none()), ("unsubscribed", true));
        assert_eq!(connection(&app, "opencode").state, "connected");
    };
    has_ended();
    held.answer();
    world.await_attnx_refreshed_with("OPENCODE_API_KEY=balance");
    world.settle();
    has_ended();
}

#[test]
fn an_opencode_go_limit_on_another_day_names_the_date_and_only_the_sender_hears_of_the_message() {
    let mut world = World::with_attnx_providers();
    let app = enable_attnx(&mut world);
    app.set(OPEN_CODE, "subscribed");
    world.settle();
    let chat = attnx_chat_on(&world, &app, GO_MODEL);
    let resets = world.now() + Duration::from_hours(48);
    app.say_to_chat(&chat, &format!("limit {}", resets.as_millisecond()));
    app.watch_chat(&chat).await_row(|row| row["_tag"] == "end");
    app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Idle);

    let when = resets.to_zoned_datetime(TimeZone::system());
    let fact = format!(
        "OpenCode Go is at its limit. It resets at {}. If Use balance is on in OpenCode Console, OpenCode takes it from your balance.",
        when.strftime("%H:%M on %Y-%m-%d")
    );
    assert_eq!(connection(&app, "opencode-go").message, Some(fact.clone()));
    assert_eq!(connection(&app, "opencode").message, None);
    assert_eq!(
        app.refused_words(&chat, "do not send"),
        format!("{fact} Your message is not sent.")
    );
    let failure = world.client().delegation_failure(&DelegateMessage {
        request_id: "at-the-limit".into(),
        agent: Some("attnx".into()),
        kind: Some(attn_protocol::SessionKind::Chat),
        model: Some(GO_MODEL.into()),
        cwd: world.path("shop").to_str().unwrap().into(),
        assignment: DelegateAssignment {
            kind: attn_protocol::DelegateAssignmentKind::New,
            brief: Some("should not run".into()),
            ..DelegateAssignment::default()
        },
        ..DelegateMessage::new()
    });
    assert!(
        failure.contains(&format!("Not started. {fact}")),
        "{failure}"
    );
    assert!(!failure.contains("Your message"), "{failure}");
    assert_eq!(world.chat_prompts(), 1);
}

#[test]
fn a_message_sent_anyway_from_an_earlier_place_goes_on_past_the_limit_and_the_next_does_not() {
    let mut world = World::with_attnx_providers();
    let app = enable_attnx(&mut world);
    app.set(OPEN_CODE, "subscribed");
    world.settle();
    let chat = attnx_chat_on(&world, &app, GO_MODEL);
    runs_on(&app, &chat, GO_MODEL);
    let resets = world.now() + Duration::from_hours(1);
    app.say_to_chat(&chat, &format!("limit {}", resets.as_millisecond()));
    app.watch_chat(&chat).await_row(|row| row["_tag"] == "end");
    app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Idle);

    let place = app.place_in_chat(&chat, "model");
    let refused = app.try_say_from(&chat, Some(place), "do not send");
    assert!(!refused.success, "the chat took a message at its limit");
    let sent = app.try_say_with(&chat, "send anyway", |m| {
        m.place = Some(place);
        m.send_anyway = Some(true);
    });
    assert!(sent.success, "{:?}", sent.failure);
    let answer = app.watch_chat(&chat).await_row(|row| {
        let answered = row["_tag"] == "assistant" && row["text"] == "you said: send anyway";
        answered || row["_tag"] == "end" && row["notStarted"] == true
    });
    assert_eq!(answer["text"], "you said: send anyway", "{answer}");
    app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Idle);
    let refused = app.refused_words(&chat, "do not send");
    assert!(refused.contains("OpenCode Go is at its limit"), "{refused}");
}

#[test]
fn settings_set_checks_the_opencode_key_and_connections_lists_both_of_its_providers() {
    let mut world = World::with_attnx_providers_beside(&[CLAUDE, CODEX]);
    enable_attnx(&mut world);
    let set = |key: &str| world.attn(&["settings", "set", OPEN_CODE, "-"], &format!("{key}\n"));
    let listed = || {
        let ran = world.attn(&["connections", "--json"], "");
        let listed: ConnectionsResult = serde_json::from_str(&ran.stdout).unwrap();
        listed.connections
    };
    let payers = || {
        let of_attnx = listed().into_iter().filter(|c| c.agent == "Attnx");
        let of_opencode = of_attnx.filter(|c| c.provider.starts_with("OpenCode"));
        of_opencode
            .map(|c| (c.provider, c.state, c.payer))
            .collect::<Vec<_>>()
    };
    let row = |provider: &str, state: &str, payer: Option<&str>| {
        (provider.into(), state.into(), payer.map(String::from))
    };
    for (key, why) in [
        (
            "wrong",
            "OpenCode refused this key: Invalid credential. Nothing is saved.",
        ),
        ("offline", " cannot reach OpenCode. Nothing is saved."),
    ] {
        let ran = set(key);
        assert!(!ran.accepted && ran.stderr.contains(why), "{ran:?}");
        assert!(!format!("{ran:?}").contains(key), "{ran:?}");
    }
    assert_eq!(
        payers(),
        [
            row("OpenCode Go", "none", None),
            row("OpenCode", "none", None)
        ]
    );

    let ran = set("balance");
    assert!(ran.accepted && ran.stderr.contains(WITHOUT_GO), "{ran:?}");
    let on_balance = || row("OpenCode", "connected", Some("OpenCode"));
    assert_eq!(
        payers(),
        [row("OpenCode Go", "unsubscribed", None), on_balance()]
    );

    let ran = set("oc_sk_made_up");
    assert!(ran.accepted && ran.stderr.contains(WITH_GO), "{ran:?}");
    assert_eq!(
        payers(),
        [
            row("OpenCode Go", "connected", Some("OpenCode Go")),
            on_balance()
        ]
    );
    let rows = listed();
    assert!(rows.iter().all(|c| !c.machine.is_empty()), "{rows:?}");
    let own = rows.iter().find(|c| c.agent == "OpenCode").unwrap();
    assert_eq!((&*own.provider, &own.payer), ("OpenCode", &None));
    let table = world.attn(&["connections"], "");
    assert!(
        table.accepted && table.stdout.starts_with("AGENT"),
        "{table:?}"
    );
    assert!(table.stdout.contains("OpenCode Go"), "{table:?}");
    assert!(!format!("{table:?}").contains("oc_sk_"), "{table:?}");
}
