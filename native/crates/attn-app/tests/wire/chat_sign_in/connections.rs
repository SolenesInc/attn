use super::*;
use crate::wire::chat_tile::{press_chord, talked};
use crate::wire::settings::harness_catalogs::{model, options};
use attn_protocol::{
    AgentCatalogResult, AgentCatalogResultMessage, ChatConnection, HarnessModel,
    HarnessModelsChangedMessage, HarnessModelsResultMessage,
};

fn account(states: [&str; 3]) -> Value {
    let connections: Vec<_> = [
        ("openai", "OpenAI"),
        ("anthropic", "Anthropic"),
        ("opencode", "OpenCode"),
    ]
    .into_iter()
    .zip(states)
    .map(|((id, name), state)| {
        let plan = state == "ChatGPT plan" || state == "ended";
        let payer = (!matches!(state, "none" | "ended" | "refused")).then(|| state.to_owned());
        ChatConnection {
            name: name.into(),
            id: id.into(),
            state: if payer.is_some() { "connected" } else { state }.into(),
            payer,
            serves: if id == "opencode" {
                vec![id.into(), "opencode-go".into()]
            } else {
                vec![id.into()]
            },
            key_set: Some(state != "none" && state != "ChatGPT plan"),
            key_setting: Some(format!("attnx.{id}_key")),
            key_page: Some("https://example.test/keys".into()),
            sign_in: if id == "openai" {
                vec!["terminal".into()]
            } else {
                vec![]
            },
            account: plan.then(|| "ada@example.com".into()),
            can_sign_out: plan.then_some(true),
            ..ChatConnection::default()
        }
    })
    .collect();
    let ready = connections.iter().any(|c| c.state == "connected");
    message(ChatProvidersResultMessage {
        agent: "attnx".into(),
        success: true,
        provider: Some(ChatProvider {
            can_sign_out: connections[0].can_sign_out,
            connections: Some(connections),
            ..account_of("attnx", "Attnx", if ready { "ready" } else { "signed_out" })
        }),
        ..ChatProvidersResultMessage::new()
    })
}

fn attnx() -> Daemon {
    let mut harness = attn_testkit::built_in_harnesses()[0].clone();
    harness.id = "attnx".into();
    harness.name = "Attnx".into();
    harness.terminal.as_mut().unwrap().options.discovery = true;
    harness.chat = harness.terminal.take();
    let daemon = Daemon::scripted().harnesses(vec![harness]);
    daemon.on("chat_model", |_| talked());
    daemon.on("chat_send", |_| talked());
    daemon.on("chat_providers", |r| {
        if r["host"] == "outpost-1" {
            account(["OpenAI key", "Anthropic key", "OpenCode Go"])
        } else {
            account(["ChatGPT plan", "Anthropic key", "OpenCode Go"])
        }
    });
    daemon
}

fn models(names: &[&str]) -> Vec<HarnessModel> {
    names
        .iter()
        .map(|name| {
            let (provider, name) = name.split_once('/').unwrap_or(("openai", name));
            HarnessModel {
                provider: provider.into(),
                family: Some(name.into()),
                access: "supported".into(),
                default_effort: Some("high".into()),
                ..model(
                    "attnx",
                    &format!("{provider}/{name}"),
                    &format!("Model {name}"),
                    None,
                    &["low", "high", "max"],
                )
            }
        })
        .collect()
}

fn offering(names: &[&str]) -> Value {
    message(HarnessModelsResultMessage {
        success: true,
        models: models(names),
        ..HarnessModelsResultMessage::new()
    })
}

fn offers(daemon: &Daemon, names: &'static [&'static str]) {
    daemon.on("harness_models", move |_| offering(names));
}

fn lab(daemon: &Daemon, names: &'static [&'static str]) {
    daemon.on("agent_catalog", move |_| {
        message(AgentCatalogResultMessage {
            success: true,
            host: "outpost-1".into(),
            catalog: Some(AgentCatalogResult {
                machine: "outpost-1".into(),
                models: Some(models(names)),
                ..AgentCatalogResult::default()
            }),
            ..AgentCatalogResultMessage::new()
        })
    });
}

fn changed(world: &mut World) {
    world.daemon.emit(HarnessModelsChangedMessage {
        harness: "attnx".into(),
        kind: "chat".into(),
        ..HarnessModelsChangedMessage::new()
    });
    world.settle();
}

fn chat(daemon: Daemon, session: Session, id: &str) -> World {
    let mut world = start_as(
        daemon,
        Session {
            agent: "attnx".into(),
            ..session
        },
    );
    let mut state = idle();
    state["model"] = json!({"harness":"attnx","model":id});
    emit(&mut world, 1, true, timeline(rows(), state));
    world
}

fn picker(names: &'static [&'static str]) -> World {
    let daemon = attnx();
    offers(&daemon, names);
    let mut world = chat(daemon, chat_session(None), &format!("openai/{}", names[0]));
    press_chord(&mut world, "mod+shift+m");
    assert!(shows(&world, FILTER), "{}", world.screen());
    world
}

#[test]
fn m4_a_change_while_the_models_are_asked_asks_again() {
    let mut world = picker(&["a"]);
    world.daemon.on("harness_models", |_| ());
    changed(&mut world);
    assert!(
        options(&world, "models")
            .iter()
            .any(|(n, ..)| n == "Model a")
    );
    let held = sent(&world, "harness_models").len();
    changed(&mut world);
    let request = world
        .daemon
        .sent_of("harness_models")
        .last()
        .unwrap()
        .clone();
    offers(&world.daemon, &["new"]);
    world.daemon.reply_to(&request, offering(&["old"]));
    world.settle();
    assert_eq!(sent(&world, "harness_models").len(), held + 1);
}

#[test]
fn m4_a_change_while_the_account_is_asked_asks_again() {
    let mut world = picker(&["a"]);
    world.daemon.on("chat_providers", |_| ());
    changed(&mut world);
    let held = sent(&world, "chat_providers").len();
    let request = world
        .daemon
        .sent_of("chat_providers")
        .last()
        .unwrap()
        .clone();
    changed(&mut world);
    world.daemon.on("chat_providers", |_| account(["none"; 3]));
    world
        .daemon
        .reply_to(&request, account(["ChatGPT plan", "none", "none"]));
    world.settle();
    assert_eq!(sent(&world, "chat_providers").len(), held + 1);
}

#[test]
fn m4_the_account_is_asked_again_after_a_reconnect() {
    let mut world = picker(&["a"]);
    press(&mut world, Key::Escape);
    let before = sent(&world, "chat_providers").len();
    let catalogs = sent(&world, "harness_models").len();
    world.reconnect();
    world.settle();
    assert!(sent(&world, "chat_providers").len() > before);
    assert!(sent(&world, "harness_models").len() > catalogs);
}

#[test]
fn a_failed_read_keeps_the_last_models_until_the_next_change() {
    let mut world = picker(&["a", "b"]);
    assert_eq!(
        sent(&world, "harness_models").last().unwrap()["renew"],
        true
    );
    world.daemon.on("harness_models", |_| {
        message(HarnessModelsResultMessage {
            success: false,
            error: Some("offline".into()),
            ..HarnessModelsResultMessage::new()
        })
    });
    world.daemon.on("chat_providers", |_| refused());
    changed(&mut world);
    assert!(
        options(&world, "models")
            .iter()
            .any(|(n, ..)| n == "Model b")
    );
    let held = sent(&world, "chat_providers").len();
    offers(&world.daemon, &["a", "c"]);
    changed(&mut world);
    assert_eq!(sent(&world, "chat_providers").len(), held + 1);
    assert!(
        options(&world, "models")
            .iter()
            .any(|(n, ..)| n == "Model c")
    );
    assert!(
        sent(&world, "harness_models")
            .last()
            .unwrap()
            .get("renew")
            .is_none()
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_change_reads_again_after_the_first_account_and_catalog_questions_failed() {
    let daemon = attnx();
    daemon.on("chat_providers", |_| refused());
    daemon.on("harness_models", |_| {
        message(HarnessModelsResultMessage {
            success: false,
            error: Some("offline".into()),
            ..HarnessModelsResultMessage::new()
        })
    });
    let mut world = chat(daemon, chat_session(None), "openai/a");
    let held = sent(&world, "chat_providers").len();
    world.daemon.on("chat_providers", |_| {
        account(["ChatGPT plan", "none", "none"])
    });
    offers(&world.daemon, &["a"]);
    changed(&mut world);
    assert_eq!(sent(&world, "chat_providers").len(), held + 1);
    assert_eq!(sent(&world, "harness_models").len(), 2);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_outpost_reads_its_own_models_and_sign_in_again_after_a_change_and_a_return() {
    let daemon = attnx();
    offers(&daemon, &["home"]);
    lab(&daemon, &["lab", "a"]);
    let mut world = chat(daemon, on_outpost(), "openai/lab");
    reached(&mut world, "reachable");
    press_chord(&mut world, "mod+shift+m");
    assert_eq!(
        sent(&world, "agent_catalog").last().unwrap()["renew_models"],
        true
    );
    assert!(
        options(&world, "models")
            .iter()
            .any(|(n, ..)| n == "Model lab")
    );
    let before = sent(&world, "chat_providers").len();
    lab(&world.daemon, &["lab", "b"]);
    changed(&mut world);
    assert!(
        options(&world, "models")
            .iter()
            .any(|(n, ..)| n == "Model b")
    );
    assert_eq!(sent(&world, "chat_providers").len(), before + 1);
    reached(&mut world, "unreachable");
    lab(&world.daemon, &["lab", "c"]);
    reached(&mut world, "reachable");
    assert!(
        options(&world, "models")
            .iter()
            .any(|(n, ..)| n == "Model c")
    );
    let reads = sent(&world, "chat_providers");
    assert_eq!(reads.len(), before + 2);
    assert!(reads.iter().all(|r| r["host"] == "outpost-1"));
    assert!(
        sent(&world, "agent_catalog")
            .last()
            .unwrap()
            .get("renew_models")
            .is_none()
    );
    assert!(sent(&world, "harness_models").is_empty());
    assert!(world.runtime_is_at_rest());
}
