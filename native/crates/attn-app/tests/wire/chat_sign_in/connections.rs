use super::*;
use crate::wire::chat_tile::{press_chord, talked};
use crate::wire::settings::harness_catalogs::{model, options};
use attn_protocol::{
    AgentCatalogResult, AgentCatalogResultMessage, ChatConnection, ChatPayer, HarnessModel,
    HarnessModelsChangedMessage, HarnessModelsResultMessage, ModelPrice,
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
            payers: payer.as_ref().map(|name| {
                let payer =
                    |serves: &str, title: &str, label: &str, short: &str, per_token: bool| {
                        ChatPayer {
                            serves: serves.into(),
                            name: title.into(),
                            label: label.into(),
                            short: short.into(),
                            per_token,
                            detail: (short == "balance").then(|| "From your balance.".into()),
                        }
                    };
                match name.as_str() {
                    "OpenCode Go" => vec![
                        payer("opencode-go", "Go plan", name, "Go", false),
                        payer(
                            "opencode",
                            "Pay as you go",
                            "OpenCode balance",
                            "balance",
                            true,
                        ),
                    ],
                    "OpenCode balance" => {
                        vec![payer("opencode", "Pay as you go", name, "balance", true)]
                    }
                    "ChatGPT plan" => vec![payer(id, name, name, "plan", false)],
                    _ => vec![payer(id, &format!("Your {name}"), name, "key", true)],
                }
            }),
            payer,
            sign_in_name: (id == "openai").then(|| "ChatGPT".into()),
            model_group: match id {
                "openai" => Some("GPT models".into()),
                "anthropic" => Some("Claude models".into()),
                _ => None,
            },
            console: Some(format!("{name} Console")),
            key_starts: Some(vec![
                match id {
                    "openai" => "sk-",
                    "anthropic" => "sk-ant-",
                    _ => "oc_sk_",
                }
                .into(),
            ]),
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
                price: Some(ModelPrice {
                    input: 1.4,
                    output: 4.4,
                }),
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

fn marked(world: &World) -> Option<String> {
    let key = world.screen().get(Target::key(FILTER)).active_descendant?;
    named(world, &key)
}

#[test]
fn control_a_marked_model_that_stays_is_picked() {
    let mut world = picker(&["a", "b", "c"]);
    press(&mut world, Key::Down);
    changed(&mut world);
    press(&mut world, Key::Enter);
    assert_eq!(
        models_picked(&world),
        [json!("openai/b")],
        "{}",
        world.screen()
    );
}

#[test]
fn control_the_marked_result_is_picked() {
    let mut world = picker(&["own", "a1", "a2"]);
    world.gesture(|app| app.type_text("openai/a"));
    world.settle();
    press(&mut world, Key::Enter);
    assert_eq!(models_picked(&world), [json!("openai/a1")]);
}

#[test]
fn m1_enter_picks_nothing_once_the_marked_model_is_gone() {
    let mut world = picker(&["a", "b", "c"]);
    press(&mut world, Key::Down);
    offers(&world.daemon, &["a", "c"]);
    changed(&mut world);
    press(&mut world, Key::Enter);
    assert!(shows(&world, FILTER));
    assert!(models_picked(&world).is_empty());
}

#[test]
fn m2_enter_picks_the_marked_result_when_one_comes_above_it() {
    let mut world = picker(&["own", "a1", "a2"]);
    world.gesture(|app| app.type_text("openai/a"));
    world.settle();
    offers(&world.daemon, &["own", "a0", "a1", "a2"]);
    changed(&mut world);
    press(&mut world, Key::Enter);
    assert_eq!(models_picked(&world), [json!("openai/a1")]);
}

#[test]
fn a_marked_result_that_disappears_leaves_enter_with_nothing_to_choose() {
    let mut world = picker(&["a", "b", "c"]);
    world.gesture(|app| app.type_text("model"));
    world.settle();
    press(&mut world, Key::Down);
    offers(&world.daemon, &["a", "c"]);
    changed(&mut world);
    press(&mut world, Key::Enter);
    assert!(shows(&world, FILTER));
    assert!(models_picked(&world).is_empty());
}

#[test]
fn the_mark_follows_a_model_and_effort_under_more_and_leaves_an_unsupported_model() {
    let mut world = picker(&["a", "b", "c"]);
    press(&mut world, Key::Down);
    press(&mut world, Key::Right);
    press(&mut world, Key::Down);
    world.daemon.on("harness_models", |_| {
        let mut next = offering(&["c", "a", "b"]);
        next["models"][2]["more"] = json!(true);
        next
    });
    changed(&mut world);
    assert_eq!(marked(&world).as_deref(), Some("max"));
    press(&mut world, Key::Left);
    assert_eq!(marked(&world).as_deref(), Some("Model b"));
    world.daemon.on("harness_models", |_| {
        let mut next = offering(&["c", "a", "b"]);
        next["models"][2]["access"] = json!("unsupported");
        next
    });
    changed(&mut world);
    press(&mut world, Key::Enter);
    assert!(shows(&world, FILTER));
    assert!(models_picked(&world).is_empty());
}

#[test]
fn the_picker_groups_a_shared_model_by_payer_and_prices_only_the_balance() {
    let mut world = picker(&["a", "opencode/shared", "opencode-go/shared", "anthropic/c"]);
    press(&mut world, Key::Left);
    assert_eq!(marked(&world).as_deref(), Some("OpenAI"));
    press(&mut world, Key::Down);
    press(&mut world, Key::Down);
    assert_eq!(marked(&world).as_deref(), Some("OpenCode"));
    assert_eq!(
        named(&world, "settings.route-picker.group.opencode-go").as_deref(),
        Some("Go plan")
    );
    assert_eq!(
        named(&world, "settings.route-picker.group.opencode").as_deref(),
        Some("Pay as you go")
    );
    let choices = options(&world, "models");
    assert_eq!(choices.len(), 2);
    assert!(choices.iter().all(|(name, ..)| name == "Model shared"));
    let price = |i| {
        world
            .screen()
            .get(Target::key(format!("settings.route-picker.model.{i}")))
            .description
    };
    assert_eq!(price(0), None);
    assert_eq!(price(1).as_deref(), Some("$1.40 / $4.40"));
    press(&mut world, Key::Right);
    press(&mut world, Key::Down);
    press(&mut world, Key::Enter);
    assert_eq!(models_picked(&world), [json!("opencode/shared")]);
}

#[test]
fn the_outpost_keeps_its_own_provider_and_mark_when_the_list_moves() {
    let daemon = attnx();
    offers(&daemon, &["home"]);
    lab(&daemon, &["lab", "b"]);
    let mut world = chat(daemon, on_outpost(), "openai/lab");
    reached(&mut world, "reachable");
    press_chord(&mut world, "mod+shift+m");
    press(&mut world, Key::Down);
    lab(&world.daemon, &["b", "lab"]);
    changed(&mut world);
    assert_eq!(
        named(&world, "settings.route-picker.group.openai").as_deref(),
        Some("Your OpenAI key")
    );
    assert_eq!(marked(&world).as_deref(), Some("Model b"));
    press(&mut world, Key::Enter);
    assert_eq!(models_picked(&world), [json!("openai/b")]);
}

#[test]
fn more_models_stays_unfolded_when_the_catalog_changes() {
    let mut world = picker(&["a", "b", "c"]);
    world.daemon.on("harness_models", |_| {
        let mut next = offering(&["a", "b", "c"]);
        next["models"][2]["more"] = json!(true);
        next
    });
    changed(&mut world);
    press(&mut world, Key::Down);
    press(&mut world, Key::Down);
    assert_eq!(marked(&world).as_deref(), Some("More models (1)"));
    press(&mut world, Key::Enter);
    assert_eq!(marked(&world).as_deref(), Some("Model c"));
    press(&mut world, Key::Up);
    changed(&mut world);
    assert!(
        options(&world, "models")
            .iter()
            .any(|(name, ..)| name == "Model c")
    );
}

#[test]
fn a_connection_that_adds_and_loses_a_hit_above_the_mark_does_not_move_it() {
    let mut world = picker(&["a", "anthropic/b", "opencode-go/shared", "opencode/shared"]);
    world.daemon.on("chat_providers", |_| {
        account(["ChatGPT plan", "none", "OpenCode Go"])
    });
    changed(&mut world);
    world.gesture(|app| app.type_text("Model"));
    world.settle();
    assert_eq!(
        options(&world, "found").last().unwrap().0,
        "Connect Anthropic"
    );
    press(&mut world, Key::Down);
    world.daemon.on("chat_providers", |_| {
        account(["ChatGPT plan", "Anthropic key", "OpenCode Go"])
    });
    changed(&mut world);
    assert_eq!(marked(&world).as_deref(), Some("Model shared"));
    world.daemon.on("chat_providers", |_| {
        account(["none", "none", "OpenCode Go"])
    });
    changed(&mut world);
    press(&mut world, Key::Enter);
    assert_eq!(models_picked(&world), [json!("opencode-go/shared")]);
}

#[test]
fn an_unavailable_account_leaves_the_last_connections_and_models_beside_the_error() {
    let mut world = picker(&["a", "b"]);
    world.daemon.on("chat_providers", |_| {
        let mut reply = account(["none"; 3]);
        reply["provider"]["status"] = json!("unavailable");
        reply["provider"]["message"] = json!("Could not read the account");
        reply
    });
    world.daemon.on("harness_models", |_| {
        message(HarnessModelsResultMessage {
            error: Some("offline".into()),
            ..HarnessModelsResultMessage::new()
        })
    });
    changed(&mut world);
    assert!(
        world
            .screen()
            .to_string()
            .contains("Could not read the account")
    );
    assert_eq!(
        named(&world, "settings.route-picker.group.openai").as_deref(),
        Some("ChatGPT plan")
    );
    assert_eq!(options(&world, "models").len(), 2);
    world.daemon.on("chat_providers", |_| {
        account(["OpenAI key", "none", "none"])
    });
    offers(&world.daemon, &["a"]);
    changed(&mut world);
    assert_eq!(
        named(&world, "settings.route-picker.group.openai").as_deref(),
        Some("Your OpenAI key")
    );
    assert_eq!(options(&world, "models").len(), 1);
    assert!(
        !world
            .screen()
            .to_string()
            .contains("Could not read the account")
    );
}
