use super::*;
use crate::wire::chat_tile::{press_chord, talked};
use crate::wire::settings::harness_catalogs::{model, options};
use attn_protocol::{
    AgentCatalogResult, AgentCatalogResultMessage, ChatConnection, ChatPayer, HarnessModel,
    HarnessModelsChangedMessage, HarnessModelsResultMessage, ModelPrice,
};

pub(crate) fn account(states: [&str; 3]) -> Value {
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

pub(crate) fn offers(daemon: &Daemon, names: &'static [&'static str]) {
    daemon.on("harness_models", move |_| offering(names));
}

pub(crate) fn lab(daemon: &Daemon, names: &'static [&'static str]) {
    daemon.on("agent_catalog", move |_| at_lab(names));
}

pub(crate) fn at_lab(names: &[&str]) -> Value {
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
    press(&mut world, Key::Right);
    press(&mut world, Key::Down);
    assert_eq!(marked(&world).as_deref(), Some("max"));
    press(&mut world, Key::Left);
    press(&mut world, Key::Enter);
    assert_eq!(models_picked(&world), [json!("opencode/shared")]);
    assert_eq!(sent(&world, "chat_model")[0]["effort"], "max");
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

fn chip(world: &World) -> String {
    world
        .screen()
        .get(Target::key(format!(
            "settings.route.chat.{}",
            crate::wire::chat_tile::SESSION
        )))
        .value
        .unwrap_or_default()
}

fn limited(model: &str, seconds: i64) -> World {
    let daemon = attnx();
    offers(&daemon, &["opencode-go/glm", "opencode/glm"]);
    daemon.on("chat_providers", move |_| {
        let mut reply = account(["none", "none", "OpenCode Go"]);
        reply["provider"]["connections"][2]["limits"] = json!([{
            "name": "5-hour", "percent": 100, "serves": ["opencode-go"],
            "resets_at": attn_testkit::WALL_START_MS / 1000 + seconds
        }]);
        reply
    });
    chat(daemon, chat_session(None), model)
}

#[test]
fn a_go_limit_resets_by_one_wake_without_a_push_and_never_charges_the_balance_model_with_it() {
    use std::time::Duration;
    let mut world = limited("opencode-go/glm", 600);
    assert!(chip(&world).contains("Go limit"), "{}", chip(&world));
    press_chord(&mut world, "mod+shift+m");
    assert_eq!(
        named(&world, "settings.route-picker.provider.opencode.status").as_deref(),
        Some("Go limit")
    );
    assert!(world.runtime_rests_for(Duration::from_secs(599)));
    world.advance(Duration::from_secs(600));
    assert_eq!(
        named(&world, "settings.route-picker.provider.opencode.status").as_deref(),
        Some("Go")
    );
    assert!(world.runtime_is_at_rest());
    press(&mut world, Key::Escape);
    assert!(chip(&world).contains("OpenCode Go"));
    let mut world = limited("opencode/glm", 600);
    assert!(chip(&world).contains("OpenCode balance"));
    send_words(&mut world, "go ahead");
    assert_eq!(sent(&world, "chat_send").len(), 1);
}

#[test]
fn a_limit_tomorrow_says_the_day() {
    let mut world = limited("opencode-go/glm", 86400);
    press_chord(&mut world, "mod+shift+m");
    let detail = named(&world, "settings.route-picker.group.opencode-go.detail").unwrap();
    assert!(
        detail.contains("at its limit until ") && detail.contains('/'),
        "{detail}"
    );
}

fn not_connected(id: &str) -> World {
    let daemon = attnx();
    offers(
        &daemon,
        &["a", "anthropic/claude", "opencode-go/glm", "opencode/glm"],
    );
    daemon.on("chat_providers", |_| account(["none"; 3]));
    chat(daemon, chat_session(None), id)
}

fn composed(world: &World) -> String {
    world
        .screen()
        .get(Target::key(COMPOSER))
        .value
        .unwrap_or_default()
}

#[test]
fn the_first_enter_opens_the_picker_without_sending_or_marking_a_model() {
    let mut world = not_connected("");
    assert!(!shows(&world, FILTER));
    assert!(chip(&world).contains("Choose a model"));
    send_words(&mut world, "waiting words");
    assert_eq!(
        named(&world, "settings.route-picker.why").as_deref(),
        Some("Choose a model to send your message.")
    );
    press(&mut world, Key::Enter);
    assert!(models_picked(&world).is_empty());
    assert!(sent(&world, "chat_send").is_empty());
    assert!(sent(&world, "chat_sign_in").is_empty());
    press(&mut world, Key::Escape);
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
    assert_eq!(composed(&world), "waiting words");
}

const FIELD: &str = "settings.route-picker.key";
const PANE: &str = "settings.route-picker.connection";

fn pane(world: &World, part: &str) -> String {
    named(world, &format!("{PANE}.{part}")).unwrap_or_default()
}

fn check(success: bool, text: &str) -> Value {
    message(SettingsUpdatedMessage {
        success: Some(success),
        notice: success.then(|| text.to_owned()),
        error: (!success).then(|| text.to_owned()),
        ..SettingsUpdatedMessage::new()
    })
}

fn sets(world: &World) -> Vec<(Value, Value)> {
    sent(world, "set_setting")
        .iter()
        .map(|r| (r["key"].clone(), r["value"].clone()))
        .collect()
}

fn paste(world: &mut World, key: &str) {
    world.gesture(|app| app.runtime.paste(key.to_owned()));
    world.settle();
}

fn waiting_for_connections() -> World {
    let daemon = attnx();
    offers(&daemon, &["a", "anthropic/claude"]);
    daemon.on("chat_providers", |_| ());
    let mut world = chat(daemon, chat_session(None), "");
    press_chord(&mut world, "mod+shift+m");
    world
}

#[test]
fn a_paste_while_the_first_connection_read_is_under_way_never_reaches_search() {
    let mut world = waiting_for_connections();
    paste(&mut world, "sk-ant-unseen");
    world.gesture(|app| app.type_text("claude"));
    world.settle();
    assert_eq!(
        world.screen().get(Target::key(FILTER)).value,
        Some("claude".into())
    );
    assert!(
        world
            .screen()
            .to_string()
            .contains("Paste again in a moment.")
    );
    let read = sent(&world, "chat_providers");
    world.daemon.reply_to(&read[0], account(["none"; 3]));
    world.settle();
    assert_eq!(focused(&world).as_deref(), Some(FILTER));
    assert!(!world.screen().to_string().contains("sk-ant-unseen"));
    paste(&mut world, "sk-ant-try-again");
    assert_eq!(focused(&world).as_deref(), Some(FIELD));
    world.daemon.on("set_setting", |_| ());
    press(&mut world, Key::Enter);
    assert_eq!(
        sets(&world),
        [(json!("attnx.anthropic_key"), json!("sk-ant-try-again"))]
    );
}

#[test]
fn a_failed_first_connection_read_does_not_block_pasting_a_model() {
    let mut world = waiting_for_connections();
    let read = sent(&world, "chat_providers");
    world.daemon.reply_to(&read[0], refused());
    world.settle();
    paste(&mut world, "model");
    assert_eq!(
        world.screen().get(Target::key(FILTER)).value,
        Some("model".into())
    );
    changed(&mut world);
    paste(&mut world, " a");
    assert_eq!(
        world.screen().get(Target::key(FILTER)).value,
        Some("model a".into())
    );
}

#[test]
fn a_paste_in_search_goes_only_to_the_key_field_with_the_longest_matching_start() {
    for (key, provider) in [
        ("sk-ant-copper", "anthropic"),
        ("sk-green", "openai"),
        ("oc_sk_blue", "opencode"),
    ] {
        let mut world = not_connected("");
        world.daemon.on("set_setting", |_| ());
        send_words(&mut world, "read this");
        world.gesture(|app| app.type_text("model"));
        world.settle();
        paste(&mut world, key);
        assert_eq!(
            focused(&world).as_deref(),
            Some(FIELD),
            "{}",
            world.screen()
        );
        assert!(!world.screen().to_string().contains(key));
        assert!(
            world
                .screen()
                .get(Target::key(FILTER))
                .value
                .unwrap_or_default()
                .is_empty()
        );
        press(&mut world, Key::Enter);
        assert_eq!(
            sets(&world),
            [(json!(format!("attnx.{provider}_key")), json!(key))]
        );
        assert!(!world.screen().to_string().contains(key));
        draft_saves(&mut world);
        assert!(
            world
                .daemon
                .sent()
                .iter()
                .filter(|r| r["cmd"] != "set_setting")
                .all(|r| !r.to_string().contains(key))
        );
    }
}

#[test]
fn a_wrong_key_is_selected_for_replacement_and_an_accepted_key_asks_for_a_pick() {
    let mut world = not_connected("");
    world.daemon.on("set_setting", |_| {
        check(
            false,
            "OpenCode refused this key: Invalid credential. Nothing is saved.",
        )
    });
    send_words(&mut world, "hold");
    press(&mut world, Key::Down);
    press(&mut world, Key::Down);
    press(&mut world, Key::Right);
    assert_eq!(focused(&world).as_deref(), Some(FIELD));
    paste(&mut world, "bad");
    press(&mut world, Key::Enter);
    assert_eq!(
        pane(&world, "said"),
        "OpenCode refused this key: Invalid credential. Nothing is saved."
    );
    assert_eq!(focused(&world).as_deref(), Some(FIELD));
    let notice = "OpenCode accepted the key. It has a Go plan.";
    world.daemon.on("set_setting", move |_| check(true, notice));
    world.daemon.on("chat_providers", |_| {
        account(["none", "none", "OpenCode Go"])
    });
    paste(&mut world, "right");
    press(&mut world, Key::Enter);
    assert_eq!(
        sets(&world),
        [
            (json!("attnx.opencode_key"), json!("bad")),
            (json!("attnx.opencode_key"), json!("right"))
        ]
    );
    assert_eq!(
        named(&world, "settings.route-picker.notice").as_deref(),
        Some(notice)
    );
    assert_eq!(
        named(&world, "settings.route-picker.why").as_deref(),
        Some("Choose a model.")
    );
    assert!(marked(&world).is_none());
    press(&mut world, Key::Enter);
    assert!(models_picked(&world).is_empty());
    press(&mut world, Key::Down);
    press(&mut world, Key::Enter);
    assert_eq!(models_picked(&world), [json!("opencode-go/glm")]);
    assert_eq!(composed(&world), "hold");
    assert!(sent(&world, "chat_send").is_empty());
    press_chord(&mut world, "mod+shift+m");
    press(&mut world, Key::Down);
    press(&mut world, Key::Down);
    assert_eq!(marked(&world).as_deref(), Some("OpenCode"));
    assert!(!shows(&world, "settings.route-picker.notice"));
}

#[test]
fn leaving_the_field_discards_its_text_and_ask_again_cannot_remove_a_key() {
    let mut world = not_connected("anthropic/claude");
    world.daemon.on("set_setting", |_| {
        check(false, "studio cannot reach Anthropic. Nothing is saved.")
    });
    send_words(&mut world, "hold");
    paste(&mut world, "test");
    press(&mut world, Key::Enter);
    assert_eq!(pane(&world, "save"), "Ask again");
    press(&mut world, Key::Escape);
    press(&mut world, Key::Up);
    press(&mut world, Key::Down);
    press(&mut world, Key::Right);
    press(&mut world, Key::Enter);
    click(&mut world, &format!("{PANE}.save"));
    assert_eq!(
        sets(&world),
        [(json!("attnx.anthropic_key"), json!("test"))]
    );
}

#[test]
fn a_slow_check_goes_on_once_after_leaving_and_only_its_provider_shows_the_answer() {
    let mut world = not_connected("anthropic/claude");
    world.daemon.on("set_setting", |_| ());
    send_words(&mut world, "hold");
    paste(&mut world, "test");
    press(&mut world, Key::Enter);
    assert_eq!(pane(&world, "save"), "Asking Anthropic…");
    press(&mut world, Key::Enter);
    press(&mut world, Key::Escape);
    press(&mut world, Key::Down);
    press(&mut world, Key::Right);
    assert_eq!(pane(&world, "name"), "OpenCode");
    let held = sent(&world, "set_setting");
    assert_eq!(held.len(), 1);
    world
        .daemon
        .reply_to(&held[0], check(false, "That key was refused."));
    world.settle();
    assert_eq!(focused(&world).as_deref(), Some(FIELD));
    assert!(!world.screen().to_string().contains("That key was refused."));
    press(&mut world, Key::Escape);
    press(&mut world, Key::Up);
    assert_eq!(pane(&world, "said"), "That key was refused.");
}

#[test]
fn after_a_drop_during_a_check_the_account_is_read_again_without_giving_a_verdict() {
    let mut world = not_connected("anthropic/claude");
    world.daemon.on("set_setting", |_| ());
    send_words(&mut world, "hold");
    paste(&mut world, "test");
    press(&mut world, Key::Enter);
    assert_eq!(pane(&world, "save"), "Asking Anthropic…");
    let before = sent(&world, "chat_providers").len();
    world.reconnect();
    world.settle();
    assert_eq!(sent(&world, "chat_providers").len(), before + 1);
    assert_eq!(pane(&world, "said"), "Not connected");
    assert_eq!(pane(&world, "save"), "Connect");
    assert_eq!(sets(&world).len(), 1);
    assert!(!shows(&world, "settings.route-picker.notice"));
}

#[test]
fn connecting_the_chats_own_model_closes_the_picker_and_only_the_next_enter_sends() {
    let mut world = not_connected("anthropic/claude");
    world.daemon.on("set_setting", |_| check(true, "Accepted"));
    send_words(&mut world, "my words");
    assert_eq!(focused(&world).as_deref(), Some(FIELD));
    world.daemon.on("chat_providers", |_| {
        account(["none", "Anthropic key", "none"])
    });
    paste(&mut world, "made-up");
    press(&mut world, Key::Enter);
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
    assert_eq!(composed(&world), "my words");
    assert!(sent(&world, "chat_send").is_empty());
    press(&mut world, Key::Enter);
    assert_eq!(sent(&world, "chat_send")[0]["text"], "my words");
}

#[test]
fn a_provider_that_loses_then_gets_a_connection_keeps_the_mark_and_no_model() {
    let mut world = picker(&["a", "anthropic/c"]);
    for (lost, got, name) in [
        (
            ["none", "Anthropic key", "none"],
            ["OpenAI key", "Anthropic key", "none"],
            "OpenAI",
        ),
        (
            ["ChatGPT plan", "none", "none"],
            ["ChatGPT plan", "Anthropic key", "none"],
            "Anthropic",
        ),
    ] {
        if name == "Anthropic" {
            press(&mut world, Key::Left);
            press(&mut world, Key::Down);
            press(&mut world, Key::Right);
        }
        world.daemon.on("chat_providers", move |_| account(lost));
        changed(&mut world);
        assert_eq!(pane(&world, "name"), name);
        assert_eq!(marked(&world).as_deref(), Some(name));
        world.daemon.on("chat_providers", move |_| account(got));
        changed(&mut world);
        assert_eq!(pane(&world, "name"), "");
        assert_eq!(marked(&world), None);
        press(&mut world, Key::Enter);
        assert!(models_picked(&world).is_empty());
    }
}

#[test]
fn a_refresh_preserves_the_pane_control_or_falls_back_to_the_first_safe_one() {
    let mut world = picker(&["a"]);
    press_chord(&mut world, "mod+e");
    assert!(
        pane(&world, "said").contains("ChatGPT plan: ada@example.com, on "),
        "{}",
        world.screen()
    );
    press(&mut world, Key::Tab);
    assert_eq!(focused(&world), Some(format!("{PANE}.sign-out")));
    changed(&mut world);
    assert_eq!(focused(&world), Some(format!("{PANE}.sign-out")));
    world.daemon.on("chat_providers", |_| {
        account(["OpenAI key", "none", "none"])
    });
    changed(&mut world);
    assert_eq!(focused(&world), Some(format!("{PANE}.back")));
    press(&mut world, Key::Enter);
    assert_eq!(marked(&world).as_deref(), Some("Model a"));
}

#[test]
fn signing_out_explains_the_price_and_enter_alone_keeps_the_plan() {
    let mut world = picker(&["a"]);
    world.daemon.on("chat_providers", |_| {
        let mut reply = account(["ChatGPT plan", "none", "none"]);
        reply["provider"]["connections"][0]["key_set"] = json!(true);
        reply
    });
    changed(&mut world);
    press_chord(&mut world, "mod+e");
    assert!(pane(&world, "said").contains("unused while the plan pays"));
    press(&mut world, Key::Tab);
    press(&mut world, Key::Enter);
    assert!(
        pane(&world, "name").starts_with("Sign out of ChatGPT on "),
        "{}",
        world.screen()
    );
    assert_eq!(
        pane(&world, "said"),
        "GPT models stop on your plan here. Chats that use one go on with your OpenAI key, which costs money for each answer."
    );
    assert_eq!(focused(&world), Some(format!("{PANE}.cancel")));
    press(&mut world, Key::Enter);
    assert!(sent(&world, "chat_sign_out").is_empty());
    press(&mut world, Key::Tab);
    press(&mut world, Key::Enter);
    press(&mut world, Key::Tab);
    world
        .daemon
        .on("chat_sign_out", |_| account(["OpenAI key", "none", "none"]));
    press(&mut world, Key::Enter);
    assert_eq!(sent(&world, "chat_sign_out").len(), 1);
    assert!(pane(&world, "said").contains("API key: Set. Pays for GPT models."));
}

#[test]
fn removing_a_key_names_its_chat_and_only_the_second_button_sends_an_empty_value() {
    let daemon = attnx();
    offers(&daemon, &["a", "opencode-go/glm"]);
    let mut world = chat(
        daemon,
        Session {
            label: "About the weather".into(),
            ..chat_session(None)
        },
        "opencode-go/glm",
    );
    press_chord(&mut world, "mod+shift+m");
    press_chord(&mut world, "mod+e");
    press(&mut world, Key::Tab);
    press(&mut world, Key::Tab);
    press(&mut world, Key::Enter);
    assert_eq!(pane(&world, "name"), "Remove the OpenCode key?");
    assert!(
        pane(&world, "said").contains("About the weather on "),
        "{}",
        pane(&world, "said")
    );
    assert!(pane(&world, "said").ends_with("The key itself stays valid at OpenCode."));
    assert_eq!(focused(&world), Some(format!("{PANE}.cancel")));
    press(&mut world, Key::Enter);
    assert!(sets(&world).is_empty());
    press(&mut world, Key::Tab);
    press(&mut world, Key::Tab);
    press(&mut world, Key::Enter);
    press_chord(&mut world, "shift+tab");
    world.daemon.on("set_setting", |_| check(true, ""));
    world.daemon.on("chat_providers", |_| account(["none"; 3]));
    press(&mut world, Key::Enter);
    assert_eq!(sets(&world), [(json!("attnx.opencode_key"), json!(""))]);
    assert_eq!(pane(&world, "said"), "Not connected");
    press(&mut world, Key::Escape);
    press(&mut world, Key::Escape);
    assert!(chip(&world).contains("not connected"));
}

fn signing_in(host: Option<&str>, id: &str) -> World {
    let daemon = attnx();
    offers(&daemon, &["a", "anthropic/c"]);
    lab(&daemon, &["a", "anthropic/c"]);
    daemon.on("chat_providers", |_| account(["none"; 3]));
    daemon.on("chat_sign_in", |_| sign_in("waiting", None));
    daemon.on("chat_sign_in_answer", |_| ());
    daemon.on("attach_session", attached);
    let session = if host.is_some() {
        on_outpost()
    } else {
        chat_session(None)
    };
    let mut world = chat(daemon, session, id);
    if host.is_some() {
        reached(&mut world, "reachable");
    }
    send_words(&mut world, "hold");
    if id.is_empty() {
        press(&mut world, Key::Right);
    }
    assert_eq!(pane(&world, "sign-in"), "Sign in with ChatGPT");
    assert_eq!(focused(&world), Some(format!("{PANE}.sign-in")));
    press(&mut world, Key::Enter);
    assert_eq!(sent(&world, "spawn_session").len(), 1, "{}", world.screen());
    shell_bound_as(&mut world, host, "attnx");
    assert_eq!(slots(&world, "rt-sign"), 1, "{}", world.screen());
    world
}

fn signed_in(world: &mut World) {
    shell_ran(world);
    world.daemon.on("chat_providers", |_| {
        account(["ChatGPT plan", "none", "none"])
    });
    let held = sent(world, "chat_sign_in_answer");
    assert_eq!(held.len(), 1);
    world
        .daemon
        .reply_to(&held[0], sign_in("succeeded", Some("ada@example.com")));
    world.settle();
}

#[test]
fn accepting_an_openai_key_keeps_the_sign_in_terminal_at_home_and_away() {
    keeps_sign_in(["OpenAI key", "none", "none"]);
}

#[test]
fn accepting_an_anthropic_key_keeps_the_sign_in_terminal_at_home_and_away() {
    keeps_sign_in(["none", "Anthropic key", "none"]);
}

#[test]
fn accepting_an_opencode_key_keeps_the_sign_in_terminal_at_home_and_away() {
    keeps_sign_in(["none", "none", "OpenCode Go"]);
}

fn keeps_sign_in(key: [&'static str; 3]) {
    for host in [None, Some("outpost-1")] {
        let mut world = signing_in(host, "");
        assert_eq!(sent(&world, "spawn_session")[0]["host"], json!(host));
        let focus = focused(&world);
        assert!(
            focus
                .as_deref()
                .is_some_and(|k| k.starts_with("chat.sign_in.terminal")),
            "{focus:?}"
        );
        world.daemon.on("chat_providers", move |_| account(key));
        changed(&mut world);
        assert_eq!(slots(&world, "rt-sign"), 1);
        assert_eq!(focused(&world), focus);
        assert!(sent(&world, "chat_sign_in_answer").is_empty());
        assert!(sent(&world, "unregister").is_empty());
        signed_in(&mut world);
        assert_eq!(slots(&world, "rt-sign"), 0);
        assert_eq!(
            named(&world, "settings.route-picker.why").as_deref(),
            Some("Choose a model.")
        );
        assert!(
            named(&world, "settings.route-picker.notice")
                .is_some_and(|s| s.contains("as ada@example.com. Your ChatGPT plan pays."))
        );
        assert!(marked(&world).is_none());
        press(&mut world, Key::Enter);
        assert!(models_picked(&world).is_empty());
        assert!(sent(&world, "chat_send").is_empty());
    }
}

#[test]
fn a_sign_in_with_the_chats_own_model_leaves_the_words_for_the_next_enter() {
    let mut world = signing_in(None, "openai/a");
    signed_in(&mut world);
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
    assert_eq!(composed(&world), "hold");
    assert!(sent(&world, "chat_send").is_empty());
    press(&mut world, Key::Enter);
    assert_eq!(sent(&world, "chat_send")[0]["text"], "hold");
}

#[test]
fn a_check_that_ends_after_escape_or_a_different_pick_leaves_the_words_and_focus_alone() {
    for pick in [false, true] {
        let mut world = not_connected("anthropic/claude");
        world.daemon.on("set_setting", |_| ());
        send_words(&mut world, "hold");
        paste(&mut world, "fake");
        press(&mut world, Key::Enter);
        press(&mut world, Key::Escape);
        if pick {
            world.daemon.on("chat_providers", |_| {
                account(["ChatGPT plan", "none", "none"])
            });
            changed(&mut world);
            press(&mut world, Key::Up);
            press(&mut world, Key::Right);
            press(&mut world, Key::Enter);
            assert_eq!(models_picked(&world), [json!("openai/a")]);
        } else {
            press(&mut world, Key::Escape);
        }
        assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
        world.gesture(|app| app.type_text(" on"));
        world.daemon.on("chat_providers", |_| {
            account(["ChatGPT plan", "Anthropic key", "none"])
        });
        world
            .daemon
            .reply_to(&sent(&world, "set_setting")[0], check(true, "Accepted"));
        world.settle();
        assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
        assert_eq!(composed(&world), "hold on");
        assert!(!shows(&world, FILTER));
        assert!(sent(&world, "chat_send").is_empty());
    }
}

#[test]
fn after_switching_chats_neither_a_late_sign_in_nor_a_key_takes_the_keyboard() {
    for key in [false, true] {
        let daemon = attnx();
        offers(&daemon, &["a", "anthropic/claude"]);
        daemon.on("chat_providers", |_| account(["none"; 3]));
        daemon.on("chat_sign_in", |_| sign_in("waiting", None));
        daemon.on("chat_sign_in_answer", |_| ());
        daemon.on("attach_session", attached);
        daemon.on("set_setting", |_| ());
        let mut model = idle();
        let id = if key { "anthropic/claude" } else { "openai/a" };
        model["model"] = json!({"harness":"attnx","model":id});
        let mut world = waiting_on(daemon, model);
        press(&mut world, Key::Enter);
        if key {
            paste(&mut world, "fake");
        }
        press(&mut world, Key::Enter);
        if !key {
            shell_bound_as(&mut world, None, "attnx");
            shell_ran(&mut world);
        }
        press(&mut world, Key::Escape);
        if shows(&world, FILTER) {
            press(&mut world, Key::Escape);
        }
        click(
            &mut world,
            &format!("sidebar.session.{}", crate::wire::chat_tile::SESSION),
        );
        let after = focused(&world);
        assert_ne!(after.as_deref(), Some(OTHER_COMPOSER));
        world.daemon.on("chat_providers", |_| {
            account(["ChatGPT plan", "Anthropic key", "none"])
        });
        let (cmd, result) = if key {
            ("set_setting", check(true, "Accepted"))
        } else {
            ("chat_sign_in_answer", signed_in_answer())
        };
        world.daemon.reply_to(&sent(&world, cmd)[0], result);
        world.settle();
        assert_eq!(focused(&world), after);
        assert!(!shows(&world, FILTER));
        assert_eq!(
            world
                .screen()
                .get(Target::key(OTHER_COMPOSER))
                .value
                .as_deref(),
            Some("words in d")
        );
        assert!(sent(&world, "chat_send").is_empty());
    }
}

#[test]
fn an_old_refusal_never_selects_the_words_in_a_reopened_key_field() {
    let mut world = not_connected("anthropic/claude");
    world.daemon.on("set_setting", |_| ());
    send_words(&mut world, "hold");
    paste(&mut world, "old");
    press(&mut world, Key::Enter);
    press(&mut world, Key::Escape);
    press(&mut world, Key::Right);
    paste(&mut world, "new");
    changed(&mut world);
    world.daemon.reply_to(
        &sent(&world, "set_setting")[0],
        check(false, "Not accepted."),
    );
    world.settle();
    paste(&mut world, " text");
    press(&mut world, Key::Enter);
    assert_eq!(sets(&world)[1].1, "new text");
}

#[test]
fn a_key_pasted_and_edited_in_the_picker_is_absent_from_the_log_and_report() {
    use crate::wire::diagnostic_report::{input_log, report_without_output, snapshotting};
    let mut world = not_connected("");
    snapshotting(&world.daemon, json!([]));
    world.daemon.on("get_command_usage", |r| {
        crate::wire::palette::history(r, Vec::new())
    });
    send_words(&mut world, "waiting");
    paste(&mut world, "sk-ant-canary");
    world.gesture(|app| app.type_text("_CANARY"));
    world.settle();
    assert_eq!(focused(&world).as_deref(), Some(FIELD));
    press(&mut world, Key::Escape);
    press(&mut world, Key::Escape);
    press(&mut world, Key::Escape);
    draft_saves(&mut world);
    let report = report_without_output(&mut world);
    assert!(report["diagnostics"]["input"].is_object());
    assert!(!report.to_string().to_lowercase().contains("canary"));
    let log = input_log(&world);
    if log.try_exists().unwrap() {
        assert!(
            !std::fs::read_to_string(log)
                .unwrap()
                .to_lowercase()
                .contains("canary")
        );
    }
}

#[test]
fn a_connection_that_arrives_in_its_pane_shows_models_without_overwriting_a_key_in_progress() {
    for editing in [false, true] {
        let mut world = not_connected("");
        send_words(&mut world, "hold");
        press(&mut world, Key::Down);
        press(&mut world, Key::Right);
        if editing {
            paste(&mut world, "fake");
        }
        world.daemon.on("chat_providers", |_| {
            account(["none", "Anthropic key", "none"])
        });
        changed(&mut world);
        if editing {
            assert_eq!(focused(&world).as_deref(), Some(FIELD));
            world.daemon.on("set_setting", |_| ());
            press(&mut world, Key::Enter);
            assert_eq!(
                sets(&world),
                [(json!("attnx.anthropic_key"), json!("fake"))]
            );
        } else {
            assert!(shows(&world, "settings.route-picker.model.0"));
            assert!(marked(&world).is_none());
            press(&mut world, Key::Enter);
            assert!(models_picked(&world).is_empty());
        }
    }
}

#[test]
fn a_new_chat_on_the_stored_model_asks_about_its_ended_sign_in_only_on_send() {
    let daemon = attnx();
    offers(&daemon, &["a", "anthropic/c"]);
    daemon.on("chat_providers", |_| {
        account(["ended", "Anthropic key", "none"])
    });
    let mut world = start_as(
        daemon,
        Session {
            agent: "attnx".into(),
            ..chat_session(None)
        },
    );
    let mut model = idle();
    model["model"] = json!({"harness":"attnx","model":"openai/a","effort":"high"});
    emit(&mut world, 1, true, timeline(json!([]), model));
    assert!(chip(&world).contains("Model a · high · sign-in ended"));
    assert!(!shows(&world, FILTER));
    send_words(&mut world, "hold");
    assert_eq!(focused(&world), Some(format!("{PANE}.sign-in")));
    assert_eq!(pane(&world, "sign-out"), "Sign out and use the key…");
    assert!(sent(&world, "chat_send").is_empty());
    assert!(models_picked(&world).is_empty());
}

#[test]
fn start_new_chats_offers_only_the_last_pick_and_saves_it_only_when_asked() {
    let daemon = attnx();
    offers(&daemon, &["a", "b"]);
    let mut world = chat(daemon, chat_session(None), "");
    world.daemon.on("set_setting", |_| check(true, ""));
    send_words(&mut world, "waiting");
    for (n, id) in [(2, "a"), (3, "b")] {
        if n == 2 {
            press(&mut world, Key::Right);
        } else {
            press_chord(&mut world, "mod+shift+m");
            press(&mut world, Key::Down);
        }
        press(&mut world, Key::Enter);
        let picked = format!("openai/{id}");
        assert_eq!(models_picked(&world).last(), Some(&json!(picked)));
        let mut state = idle();
        state["model"] = json!({"harness":"attnx","model":picked,"effort":"high"});
        emit(
            &mut world,
            n,
            true,
            timeline(
                json!([{"_tag":"notice","id":format!("n{n}"),"event":"model","entry":n,"text":"Switched model"}]),
                state,
            ),
        );
        assert_eq!(
            named(&world, "tile.c.chat.runs-on"),
            Some(format!("This chat runs on Model {id}."))
        );
        assert!(sets(&world).is_empty());
    }
    click(&mut world, "tile.c.chat.start-on");
    assert_eq!(
        sets(&world),
        [
            (json!("new_chat_harness"), json!("attnx")),
            (json!("new_chat_model"), json!("openai/b")),
            (json!("new_chat_effort"), json!("high"))
        ]
    );
    assert_eq!(composed(&world), "waiting");
    assert!(sent(&world, "chat_send").is_empty());
}

fn refuse_send(world: &mut World, kind: &str) {
    let request = world.daemon.sent_of("chat_send").remove(0);
    world.daemon.reply_to(
        &request,
        attn_protocol::ChatResultMessage {
            success: false,
            failure: Some(attn_protocol::ChatFailure {
                kind: kind.into(),
                text: "Not sent".into(),
                ..Default::default()
            }),
            ..attn_protocol::ChatResultMessage::new()
        },
    );
    world.settle();
}

#[test]
fn m9_a_refused_message_brings_back_the_one_that_waits_behind_it() {
    let daemon = attnx();
    offers(&daemon, &["a", "anthropic/claude"]);
    daemon.on("chat_send", |_| ());
    let mut world = chat(daemon, chat_session(None), "anthropic/claude");
    send_words(&mut world, "first");
    send_words(&mut world, "second");
    world.gesture(|app| app.type_text("typing"));
    world.settle();
    world.daemon.on("chat_providers", |_| {
        account(["ChatGPT plan", "refused", "none"])
    });
    refuse_send(&mut world, "key_refused");
    assert_eq!(sent(&world, "chat_send").len(), 1);
    assert_eq!(pane(&world, "name"), "Anthropic", "{}", world.screen());
    assert_eq!(focused(&world).as_deref(), Some(FIELD));
    press(&mut world, Key::Escape);
    if shows(&world, FILTER) {
        press(&mut world, Key::Escape);
    }
    assert_eq!(composed(&world), "first\n\nsecond\n\ntyping");
}

#[test]
fn a_refusal_returns_the_pictures_and_files_still_uploading_before_the_new_draft() {
    use crate::wire::{chat_pictures as pictures, dropped_files as files};
    let daemon = attnx();
    lab(&daemon, &["a", "b"]);
    daemon.on("chat_send", |_| ());
    daemon.on("attachment_put", |_| ());
    daemon.on("file_bring", |_| ());
    let mut world = chat(daemon, on_outpost(), "openai/a");
    send_words(&mut world, "one");
    send_words(&mut world, "two");
    let shot = pictures::paste(&mut world, &pictures::png(40, 30));
    world.gesture(|app| app.type_text("three"));
    world.settle();
    press(&mut world, Key::Enter);
    let path = world.data_dir().with_file_name("four.pdf");
    std::fs::write(&path, b"%PDF-1.7").unwrap();
    files::drop_on_chat(&mut world, &[path]);
    world.gesture(|app| app.type_text("four"));
    world.settle();
    press(&mut world, Key::Enter);
    send_words(&mut world, "five");
    world.gesture(|app| app.type_text("six"));
    world.settle();
    lab(&world.daemon, &["b"]);
    refuse_send(&mut world, "model_not_offered");
    let why = named(&world, "settings.route-picker.why").unwrap();
    assert!(why.contains("no longer offered"), "{why}");
    assert_eq!(marked(&world), None);
    let put = world.daemon.sent_of("attachment_put").remove(0);
    let bring = world.daemon.sent_of("file_bring").remove(0);
    world.daemon.reply_to(&put, pictures::taken(&put));
    files::arrived(&mut world, &bring, "/cache/1/four.pdf");
    assert_eq!(sent(&world, "chat_send").len(), 1);
    press(&mut world, Key::Escape);
    assert_eq!(
        composed(&world),
        "one\n\ntwo\n\nPicture 1 three\n\nfour.pdf four\n\nfive\n\nsix"
    );
    assert_eq!(pictures::attached(&world), std::slice::from_ref(&shot));
    lab(&world.daemon, &["a", "b"]);
    changed(&mut world);
    press(&mut world, Key::Enter);
    assert_eq!(
        pictures::sends(&world)[1],
        (
            "one\n\ntwo\n\n[Picture 1] three\n\n`/cache/1/four.pdf` four\n\nfive\n\nsix".into(),
            vec![shot]
        )
    );
}

#[test]
fn a_late_check_after_a_refusal_never_opens_the_picker_in_another_chat() {
    let daemon = attnx();
    offers(&daemon, &["a", "anthropic/claude"]);
    daemon.on("chat_send", |_| ());
    let mut model = idle();
    model["model"] = json!({"harness":"attnx","model":"anthropic/claude"});
    let mut world = waiting_on(daemon, model);
    press(&mut world, Key::Enter);
    world.daemon.on("chat_providers", |_| ());
    refuse_send(&mut world, "key_refused");
    let check = world.daemon.sent_of("chat_providers").pop().unwrap();
    assert!(!shows(&world, FILTER));
    click(
        &mut world,
        &format!("sidebar.session.{}", crate::wire::chat_tile::SESSION),
    );
    let after = focused(&world);
    world
        .daemon
        .reply_to(&check, account(["ChatGPT plan", "refused", "none"]));
    world.settle();
    assert!(!shows(&world, FILTER));
    assert_eq!(focused(&world), after);
    assert_eq!(
        world
            .screen()
            .get(Target::key(OTHER_COMPOSER))
            .value
            .as_deref(),
        Some("words in d")
    );
}

#[test]
fn a_refusal_unrelated_to_the_model_returns_the_draft_without_a_connection_check() {
    let daemon = attnx();
    offers(&daemon, &["a"]);
    daemon.on("chat_send", |_| ());
    let mut world = chat(daemon, chat_session(None), "openai/a");
    send_words(&mut world, "first");
    let before = sent(&world, "chat_providers").len();
    refuse_send(&mut world, "storage_failed");
    assert_eq!(sent(&world, "chat_providers").len(), before);
    assert!(!shows(&world, FILTER));
    assert_eq!(composed(&world), "first");
}
