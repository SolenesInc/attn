use std::time::Duration;

use attn_protocol::{
    ChatConnection, ChatProvidersMessage, ChatProvidersResultMessage, HarnessModelsChangedMessage,
    HarnessModelsMessage, HarnessModelsResultMessage, Session,
};
use attn_testworld::{App, Gate, World};
use jiff::Timestamp;

pub const OPEN_CODE: &str = "attnx.opencode_key";
pub const OPEN_AI: &str = "attnx.openai_key";

pub fn enable_attnx(world: &mut World) -> App {
    let app = world.app();
    app.set("chat_agents_enabled", "true");
    app.set("attnx_chat_enabled", "true");
    app
}

pub fn connections(app: &App) -> Vec<ChatConnection> {
    let get = ChatProvidersMessage {
        agent: "attnx".into(),
        request_id: "account".into(),
        ..ChatProvidersMessage::new()
    };
    let reply = app.request(
        &get,
        "chat_providers_result",
        |m: &ChatProvidersResultMessage| m.request_id == get.request_id,
    );
    assert!(reply.success, "{:?}", reply.error);
    reply.provider.unwrap().connections.unwrap()
}

#[test]
fn attnx_names_each_keys_start_and_one_opencode_key_connects_go_only_with_a_subscription() {
    let mut world = World::with_attnx_providers();
    let app = enable_attnx(&mut world);
    let signed_out = connections(&app);
    for c in &signed_out[..2] {
        let hash = c
            .logo
            .clone()
            .unwrap_or_else(|| panic!("no mark for {}", c.id));
        let ask = attn_protocol::HarnessLogoMessage {
            hash,
            request_id: c.id.clone(),
            ..attn_protocol::HarnessLogoMessage::new()
        };
        let mark = app.request(
            &ask,
            "harness_logo_result",
            |m: &attn_protocol::HarnessLogoResultMessage| m.request_id == ask.request_id,
        );
        assert!(
            mark.success && mark.logo.is_some(),
            "{}: {:?}",
            c.id,
            mark.error
        );
    }
    assert_ne!(signed_out[0].logo, signed_out[1].logo);
    let starts: Vec<_> = signed_out
        .iter()
        .map(|c| (c.id.as_str(), c.key_starts.as_ref().unwrap()[0].as_str()))
        .collect();
    assert_eq!(
        starts,
        [
            ("openai", "sk-"),
            ("anthropic", "sk-ant-"),
            ("opencode-go", "oc_sk_"),
            ("opencode", "oc_sk_")
        ]
    );
    let on_key = |key| {
        app.set(OPEN_CODE, key);
        app.await_event(
            "harness_models_changed",
            |m: &HarnessModelsChangedMessage| m.harness == "attnx",
        );
        let on_key = connections(&app)
            .into_iter()
            .filter(|c| c.key_setting.as_deref() == Some(OPEN_CODE));
        on_key
            .map(|c| {
                let payer = c.payers.into_iter().flatten().next();
                (
                    c.id,
                    c.state,
                    payer.map(|p| (p.serves, p.label, p.per_token)),
                )
            })
            .collect::<Vec<_>>()
    };
    let row = |id: &str, state: &str, payer: Option<(&str, bool)>| {
        let payer = payer.map(|(label, per_token)| (id.to_owned(), label.to_owned(), per_token));
        (id.to_owned(), state.to_owned(), payer)
    };
    let balance = || row("opencode", "connected", Some(("OpenCode", true)));
    assert_eq!(
        on_key("subscribed"),
        [
            row("opencode-go", "connected", Some(("OpenCode Go", false))),
            balance()
        ]
    );
    assert_eq!(
        on_key("balance"),
        [row("opencode-go", "unsubscribed", None), balance()]
    );
    assert_eq!(
        on_key(""),
        [
            row("opencode-go", "none", None),
            row("opencode", "none", None)
        ]
    );
}

fn payer(app: &App, provider: &str) -> Option<String> {
    let connections = connections(app);
    let connection = connections.iter().find(|c| c.id == provider).unwrap();
    connection.payer.clone()
}

fn since(app: &App, provider: &str, state: &str) -> Option<Timestamp> {
    let connections = connections(app);
    let connection = connections.iter().find(|c| c.id == provider).unwrap();
    assert_eq!(connection.state, state, "{connection:?}");
    connection.since.as_ref().map(|time| time.parse().unwrap())
}

fn refresh(app: &App) {
    let get = HarnessModelsMessage {
        harness: "attnx".into(),
        kind: attn_protocol::SessionKind::Chat,
        refresh: Some(true),
        request_id: "refresh".into(),
        ..HarnessModelsMessage::new()
    };
    let reply = app.request(
        &get,
        "harness_models_result",
        |m: &HarnessModelsResultMessage| m.request_id == get.request_id,
    );
    assert!(reply.success, "{:?}", reply.error);
}

#[test]
fn attnx_keeps_the_key_acceptance_time_across_refreshes_and_changes_to_another_key() {
    let mut world = World::with_attnx_providers();
    let app = enable_attnx(&mut world);
    app.set(OPEN_CODE, "subscribed");
    let accepted = world.now();
    world.advance(Duration::from_mins(1));
    app.set(OPEN_AI, "sk-new");
    world.settle();
    refresh(&app);
    assert_eq!(since(&app, "opencode", "connected"), Some(accepted));
    assert_eq!(since(&app, "openai", "connected"), Some(world.now()));
    app.set(OPEN_CODE, "");
    assert_eq!(since(&app, "opencode", "none"), None);
}

#[test]
fn attnx_keeps_the_first_refusal_time_until_a_refresh_accepts_the_key() {
    let mut world = World::with_attnx_providers();
    let app = enable_attnx(&mut world);
    app.set(OPEN_CODE, "subscribed");
    world.advance(Duration::from_mins(1));
    world.refuse_opencode(true);
    refresh(&app);
    let refused = world.now();
    assert_eq!(since(&app, "opencode", "refused"), Some(refused));
    world.advance(Duration::from_mins(1));
    app.set(OPEN_AI, "sk-new");
    world.settle();
    refresh(&app);
    assert_eq!(since(&app, "opencode", "refused"), Some(refused));
    world.refuse_opencode(false);
    refresh(&app);
    assert_eq!(since(&app, "opencode", "connected"), Some(world.now()));
}

pub fn idle_attnx_chat(world: &World, app: &App) -> Session {
    let chat = world.spawn(app, "attnx", &world.path("shop"), |m| {
        m.kind = Some(attn_protocol::SessionKind::Chat);
        m.model = Some("openai/gpt-6.1-terra".into());
    });
    app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Idle)
}

fn refused_run(world: &World, app: &App, before_reply: impl FnOnce()) {
    let idle = idle_attnx_chat(world, app);
    let chat = idle.id.clone();
    let gate = Gate::new(world, "refuse");
    app.say_to_chat(chat.as_str(), &gate.failure_words());
    world.await_chat_prompt(&gate.failure_words());
    let working = app.await_state_after(&idle, |s| s.state == attn_protocol::SessionState::Working);
    before_reply();
    gate.open();
    app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);
}

#[test]
fn attnx_dates_a_run_refusal_but_forgets_both_key_times_on_restart() {
    let mut world = World::with_attnx_providers();
    let app = enable_attnx(&mut world);
    app.set(OPEN_AI, "sk-refused");
    app.set(OPEN_CODE, "subscribed");
    let paid = payer(&app, "openai");
    assert_eq!(paid.as_deref(), Some("ChatGPT (API)"));
    world.advance(Duration::from_mins(1));
    refused_run(&world, &app, || {});
    assert_eq!(since(&app, "openai", "refused"), Some(world.now()));
    assert_eq!(payer(&app, "openai"), paid);
    world.restart();
    let app = world.app();
    world.settle();
    refresh(&app);
    for id in ["openai", "opencode"] {
        assert_eq!(since(&app, id, "connected"), None);
    }
}

#[test]
fn attnx_ignores_a_refusal_that_arrives_after_accepting_a_replacement_key() {
    let mut world = World::with_attnx_providers();
    let app = enable_attnx(&mut world);
    app.set(OPEN_AI, "sk-refused");
    world.advance(Duration::from_mins(1));
    let replacement = world.now();
    refused_run(&world, &app, || {
        app.set(OPEN_AI, "sk-replacement");
        world.advance(Duration::from_mins(1));
    });
    assert_eq!(since(&app, "openai", "connected"), Some(replacement));
}
