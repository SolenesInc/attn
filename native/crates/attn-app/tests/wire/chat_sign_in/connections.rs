mod recovery;

use super::*;
use crate::wire::chat_tile::{press_chord, talked};
use crate::wire::settings::harness_catalogs::{model, options};
use attn_protocol::{
    AgentCatalogResult, AgentCatalogResultMessage, ChatConnection, ChatPayer, HarnessModel,
    HarnessModelsChangedMessage, HarnessModelsResultMessage, ModelPrice,
    SessionUnregisteredMessage,
};

const NO_GO: &str = "This OpenCode key has no Go subscription. Choose another model.";

fn key_name(provider: &str) -> &str {
    provider.strip_suffix(" Go").unwrap_or(provider)
}

fn connection_message(id: &str, name: &str, state: &str) -> Option<String> {
    match state {
        "none" if id == "openai" => Some("OpenAI needs a sign-in with ChatGPT, in Settings → Chat, or an API key in attnx.openai_key".into()),
        "none" => Some(format!("{} needs an API key in attnx.{}_key", key_name(name), key_of(id))),
        "unsubscribed" => Some(NO_GO.into()),
        "ended" => Some("The sign-in with ChatGPT has ended: sign in again in Settings → Chat, or sign out there to use the API key in attnx.openai_key".into()),
        "refused" => Some(format!("{} refused the key. Replace it in Settings → Chat.", key_name(name))),
        _ => None,
    }
}

/// What the key of a provider is called: OpenCode Go and OpenCode share one.
fn key_of(id: &str) -> &str {
    id.strip_suffix("-go").unwrap_or(id)
}

/// The accounts of OpenAI, Anthropic and OpenCode. OpenCode's key pays for "OpenCode Go" and
/// OpenCode, or for "OpenCode" alone.
pub(crate) fn provider(states: [&str; 3]) -> ChatProvider {
    let [go, balance] = match states[2] {
        "OpenCode Go" => ["OpenCode Go", "OpenCode"],
        "OpenCode" => ["unsubscribed", "OpenCode"],
        state => [state; 2],
    };
    let connections: Vec<_> = [
        ("openai", "OpenAI", states[0]),
        ("anthropic", "Anthropic", states[1]),
        ("opencode-go", "OpenCode Go", go),
        ("opencode", "OpenCode", balance),
    ]
    .into_iter()
    .map(|(id, name, state)| {
        let plan = state == "ChatGPT" || state == "ended";
        let payer = (!matches!(state, "none" | "ended" | "refused" | "unsubscribed"))
            .then(|| state.to_owned());
        ChatConnection {
            name: name.into(),
            id: id.into(),
            state: if payer.is_some() { "connected" } else { state }.into(),
            payers: payer.as_ref().map(|label| {
                let (name, short) = match label.as_str() {
                    "OpenCode Go" => (label.clone(), "included"),
                    "OpenCode" => (label.clone(), "balance"),
                    "ChatGPT" | "ChatGPT (API)" => (label.clone(), label.as_str()),
                    _ => (format!("Your {label}"), "key"),
                };
                vec![ChatPayer {
                    serves: id.into(),
                    name,
                    label: label.clone(),
                    short: short.into(),
                    per_token: !matches!(label.as_str(), "ChatGPT" | "OpenCode Go"),
                    detail: (short == "balance").then(|| {
                        "From your balance. OpenCode does not tell attn how much is left.".into()
                    }),
                }]
            }),
            payer: match state {
                "ended" => Some("ChatGPT".into()),
                "refused" if id == "anthropic" => Some(format!("{name} key")),
                "refused" if id == "openai" => Some("ChatGPT (API)".into()),
                "refused" => Some(name.into()),
                _ => payer,
            },
            sign_in_name: (id == "openai").then(|| "ChatGPT".into()),
            model_group: match id {
                "openai" => Some("GPT models".into()),
                "anthropic" => Some("Claude models".into()),
                _ => None,
            },
            console: Some(if id == "openai" {
                "OpenAI Platform".into()
            } else if id == "anthropic" {
                "Anthropic Console".into()
            } else {
                "OpenCode Console".into()
            }),
            usage_page: (id != "anthropic").then(|| "https://example.test/usage".into()),
            key_starts: Some(vec![
                match id {
                    "openai" => "sk-",
                    "anthropic" => "sk-ant-",
                    _ => "oc_sk_",
                }
                .into(),
            ]),
            serves: vec![id.into()],
            message: connection_message(id, name, state),
            key_set: Some(state != "none" && state != "ChatGPT"),
            key_setting: Some(format!("attnx.{}_key", key_of(id))),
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
    let label = if states[0] == "ChatGPT" {
        connections[0].account.clone()
    } else {
        ready.then(|| {
            connections
                .iter()
                .filter(|c| c.state == "connected")
                .map(|c| format!("{} API key", c.name))
                .collect::<Vec<_>>()
                .join(", ")
        })
    };
    ChatProvider {
        account: label,
        can_sign_out: connections[0].can_sign_out,
        message: (states[0] == "ended").then(|| "The sign-in with ChatGPT has ended".into()),
        connections: Some(connections),
        ..account_of("attnx", "Attnx", if ready { "ready" } else { "signed_out" })
    }
}

pub(crate) fn listed_at(host: &str, provider: ChatProvider) -> Value {
    message(ChatProvidersResultMessage {
        agent: "attnx".into(),
        host: host.into(),
        success: true,
        provider: Some(provider),
        ..ChatProvidersResultMessage::new()
    })
}

fn without_account(status: &str, why: &str) -> ChatProvider {
    let mut account = provider(["none"; 3]);
    account.status = attn_protocol::ChatProviderStatus::from_wire(status);
    account.message = Some(why.into());
    account.sign_in.clear();
    for c in account.connections.iter_mut().flatten() {
        c.message = None;
    }
    account
}

pub(crate) fn unavailable(r: &Value) -> Value {
    listed_at(
        r["host"].as_str().unwrap_or_default(),
        without_account("unavailable", "Could not read the account"),
    )
}

fn refused() -> Value {
    message(ChatProvidersResultMessage {
        agent: "attnx".into(),
        error: Some("Attnx is not available".into()),
        ..ChatProvidersResultMessage::new()
    })
}

fn account(states: [&str; 3]) -> Value {
    listed_at("", provider(states))
}

fn attnx() -> Daemon {
    let harness = crate::wire::settings::harness_catalogs::chat_harness("attnx", "Attnx");
    let daemon = Daemon::scripted().harnesses(vec![harness]);
    daemon.on("chat_model", |_| talked());
    daemon.on("chat_send", |_| talked());
    daemon.on("chat_providers", |r| {
        if r["host"] == "outpost-1" {
            listed_at(
                "outpost-1",
                provider(["ChatGPT (API)", "Anthropic key", "OpenCode Go"]),
            )
        } else {
            account(["ChatGPT", "Anthropic key", "OpenCode Go"])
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
                tier_name: Some(format!("{provider}/{name}")),
                access: attn_protocol::ModelCapabilitySupport::Supported,
                one_shot: attn_protocol::ModelCapabilitySupport::Unsupported,
                more: Some(false),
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
    home_models(models(names))
}

fn home_models(models: Vec<HarnessModel>) -> Value {
    message(HarnessModelsResultMessage {
        success: true,
        models,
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
    lab_models(models(names))
}

fn lab_models(list: Vec<HarnessModel>) -> Value {
    message(AgentCatalogResultMessage {
        success: true,
        host: "outpost-1".into(),
        catalog: Some(AgentCatalogResult {
            machine: "outpost-1".into(),
            models: Some(list),
            ..AgentCatalogResult::default()
        }),
        ..AgentCatalogResultMessage::new()
    })
}

fn connected(daemon: &Daemon, names: &[&str], states: [&str; 3]) {
    let account = provider(states);
    let mut list = models(names);
    for model in &mut list {
        let c = account
            .connections
            .iter()
            .flatten()
            .find(|c| c.serves.contains(&model.provider))
            .unwrap();
        model.detail = match c.state.as_str() {
            "none" if c.sign_in.is_empty() => format!(
                "{} needs {}, and Attnx has no {} key.",
                model.name,
                c.name,
                key_name(&c.name)
            ),
            "connected" => continue,
            _ => c.message.clone().unwrap(),
        };
        model.access = attn_protocol::ModelCapabilitySupport::Unsupported;
    }
    daemon.on("chat_providers", move |r| {
        listed_at(r["host"].as_str().unwrap_or_default(), account.clone())
    });
    let home = list.clone();
    daemon.on("harness_models", move |_| home_models(home.clone()));
    daemon.on("agent_catalog", move |_| lab_models(list.clone()));
}

fn changed(world: &mut World) {
    world.daemon.emit(HarnessModelsChangedMessage {
        harness: "attnx".into(),
        kind: attn_protocol::SessionKind::Chat,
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
    assert_eq!(sent(&world, "harness_models").len(), held);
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
    let rows = options(&world, "models");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "Model new");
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
    assert_eq!(sent(&world, "chat_providers").len(), held);
    connected(&world.daemon, &["a"], ["none"; 3]);
    world
        .daemon
        .reply_to(&request, account(["ChatGPT", "none", "none"]));
    world.settle();
    assert_eq!(sent(&world, "chat_providers").len(), held + 1);
    assert_eq!(pane(&world, "sign-in"), "Sign in with ChatGPT");
    assert!(!shows(&world, "settings.route-picker.models"));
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
    world
        .daemon
        .on("chat_providers", |_| account(["ChatGPT", "none", "none"]));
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
fn enter_never_sets_an_effort_unless_the_model_or_the_person_chose_one() {
    let mut world = picker(&["a", "b"]);
    press(&mut world, Key::Enter);
    assert!(sent(&world, "chat_model").is_empty());
    press_chord(&mut world, "mod+shift+m");
    press(&mut world, Key::Down);
    assert!(
        options(&world, "efforts")
            .iter()
            .all(|(_, marked, _)| !marked)
    );
    press(&mut world, Key::Enter);
    let picked = sent(&world, "chat_model");
    assert_eq!(picked[0]["model"], "openai/b");
    assert!(picked[0].get("effort").is_none());
    press_chord(&mut world, "mod+shift+m");
    press(&mut world, Key::Right);
    assert_eq!(marked(&world).as_deref(), Some("low"));
    press(&mut world, Key::Left);
    press(&mut world, Key::Enter);
    assert_eq!(sent(&world, "chat_model")[1]["effort"], "low");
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

fn hints(world: &World) -> String {
    world
        .screen()
        .descendants(Target::key("settings.route-picker.footer"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect::<Vec<_>>()
        .join(" | ")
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
    let search = hints(&world);
    assert!(search.contains("esc back"), "{search}");
    assert!(!search.contains("connection"), "{search}");
    press(&mut world, Key::Escape);
    assert!(shows(&world, FILTER));
    assert!(hints(&world).contains("connection"));
    press_chord(&mut world, "mod+e");
    assert!(shows(&world, PANE));
}

#[test]
fn the_mark_follows_a_model_and_effort_under_more_and_leaves_an_unsupported_model() {
    let mut world = picker(&["a", "b", "c"]);
    press(&mut world, Key::Down);
    press(&mut world, Key::Right);
    press(&mut world, Key::Down);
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
        next["models"][2]["detail"] = json!("Model b is no longer offered. Choose another model.");
        next
    });
    changed(&mut world);
    press(&mut world, Key::Enter);
    assert!(shows(&world, FILTER));
    assert!(models_picked(&world).is_empty());
}

#[test]
fn the_picker_offers_a_shared_model_from_opencode_go_and_at_a_price_from_opencode() {
    let mut world = picker(&["a", "opencode/shared", "opencode-go/shared", "anthropic/c"]);
    press(&mut world, Key::Left);
    assert_eq!(marked(&world).as_deref(), Some("OpenAI"));
    press(&mut world, Key::Down);
    press(&mut world, Key::Down);
    for (provider, name, paid, price) in [
        ("opencode-go", "OpenCode Go", "included", None),
        ("opencode", "OpenCode", "balance", Some("$1.40 / $4.40")),
    ] {
        assert_eq!(marked(&world).as_deref(), Some(name));
        assert_eq!(
            named(
                &world,
                &format!("settings.route-picker.provider.{provider}.status")
            )
            .as_deref(),
            Some(paid)
        );
        assert_eq!(
            named(&world, &format!("settings.route-picker.group.{provider}")).as_deref(),
            Some(name)
        );
        let choices = options(&world, "models");
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].0, "Model shared");
        let shared = Target::key("settings.route-picker.model.0");
        assert_eq!(world.screen().get(shared).description.as_deref(), price);
        press(&mut world, Key::Down);
    }
    press(&mut world, Key::Right);
    press(&mut world, Key::Right);
    press(&mut world, Key::Down);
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
        Some("ChatGPT (API)")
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
    let names = &["a", "anthropic/b", "opencode-go/shared", "opencode/shared"];
    let mut world = picker(names);
    connected(&world.daemon, names, ["ChatGPT", "none", "OpenCode Go"]);
    changed(&mut world);
    world.gesture(|app| app.type_text("Model"));
    world.settle();
    assert_eq!(
        options(&world, "found").last().unwrap().0,
        "Connect Anthropic"
    );
    press(&mut world, Key::Down);
    connected(
        &world.daemon,
        names,
        ["ChatGPT", "Anthropic key", "OpenCode Go"],
    );
    changed(&mut world);
    assert_eq!(marked(&world).as_deref(), Some("Model shared"));
    connected(&world.daemon, names, ["none", "none", "OpenCode Go"]);
    changed(&mut world);
    press(&mut world, Key::Enter);
    assert_eq!(models_picked(&world), [json!("opencode-go/shared")]);
}

#[test]
fn an_unavailable_account_leaves_the_last_connections_and_models_beside_the_error() {
    let mut world = picker(&["a", "b"]);
    world.daemon.on("chat_providers", unavailable);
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
        Some("ChatGPT")
    );
    assert_eq!(options(&world, "models").len(), 2);
    world.daemon.on("chat_providers", |_| {
        account(["ChatGPT (API)", "none", "none"])
    });
    offers(&world.daemon, &["a"]);
    changed(&mut world);
    assert_eq!(
        named(&world, "settings.route-picker.group.openai").as_deref(),
        Some("ChatGPT (API)")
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

fn limited_account(seconds: i64) -> Value {
    let mut reply = account(["ChatGPT", "Anthropic key", "OpenCode Go"]);
    reply["provider"]["connections"][2]["limits"] = json!([{
        "name": "5-hour", "percent": 100, "serves": ["opencode-go"],
        "resets_at": attn_testkit::WALL_START_MS / 1000 + seconds
    }]);
    reply
}

fn at_limit(daemon: &Daemon, seconds: i64) {
    daemon.on("chat_providers", move |_| limited_account(seconds));
}

fn limited(model: &str, seconds: i64) -> World {
    let daemon = attnx();
    offers(&daemon, &["opencode-go/glm", "opencode/glm"]);
    at_limit(&daemon, seconds);
    chat(daemon, chat_session(None), model)
}

#[test]
fn a_go_model_on_a_key_without_go_explains_why_it_cannot_answer() {
    let daemon = attnx();
    offers(&daemon, &["opencode-go/glm", "opencode/glm"]);
    let mut world = chat(daemon, chat_session(None), "opencode-go/glm");
    assert!(chip(&world).contains("OpenCode Go"));
    connected(
        &world.daemon,
        &["opencode-go/glm", "opencode/glm"],
        ["ChatGPT", "Anthropic key", "OpenCode"],
    );
    changed(&mut world);
    assert!(
        chip(&world).contains("Model glm · OpenCode Go"),
        "{}",
        chip(&world)
    );
    send_words(&mut world, "hold");
    assert_eq!(
        named(&world, "settings.route-picker.why").as_deref(),
        Some(NO_GO)
    );
    assert_eq!(
        pane(&world, "said"),
        "Your key has no OpenCode Go subscription"
    );
    assert_eq!(pane(&world, "usage"), "Subscribe in OpenCode Console");
    press(&mut world, Key::Enter);
    press(&mut world, Key::Enter);
    assert!(
        models_picked(&world).is_empty(),
        "Enter switched to the balance"
    );
    assert!(sent(&world, "chat_send").is_empty());
    assert!(marked(&world).is_none());
    press(&mut world, Key::Escape);
    press_chord(&mut world, "mod+shift+m");
    assert_eq!(
        named(&world, "settings.route-picker.why").as_deref(),
        Some(NO_GO)
    );
    assert_eq!(marked(&world).as_deref(), Some("OpenCode Go"));
    press(&mut world, Key::Enter);
    assert!(models_picked(&world).is_empty());
    press(&mut world, Key::Escape);
    press(&mut world, Key::Escape);
    offers(&world.daemon, &["opencode/glm"]);
    changed(&mut world);
    assert!(chip(&world).ends_with("OpenCode Go"), "{}", chip(&world));
    assert_eq!(composed(&world), "hold");
}

#[test]
fn a_go_limit_resets_by_one_wake_without_a_push_and_never_charges_the_balance_model_with_it() {
    use std::time::Duration;
    let mut world = limited("opencode-go/glm", 600);
    assert!(chip(&world).ends_with("OpenCode Go"), "{}", chip(&world));
    press_chord(&mut world, "mod+shift+m");
    assert_eq!(
        named(&world, "settings.route-picker.provider.opencode-go.status").as_deref(),
        Some("100% used")
    );
    assert!(world.runtime_rests_for(Duration::from_secs(599)));
    world.advance(Duration::from_secs(600));
    assert_eq!(
        named(&world, "settings.route-picker.provider.opencode-go.status").as_deref(),
        Some("included")
    );
    assert!(world.runtime_is_at_rest());
    press(&mut world, Key::Escape);
    assert!(chip(&world).contains("OpenCode Go"));
    let mut world = limited("opencode/glm", 600);
    assert!(chip(&world).ends_with(" · OpenCode"), "{}", chip(&world));
    send_words(&mut world, "go ahead");
    assert_eq!(sent(&world, "chat_send").len(), 1);
}

#[test]
fn the_picker_shows_the_used_up_period_as_usage_and_leaves_the_limit_to_the_card() {
    let mut world = limited("opencode-go/glm", 600);
    world.daemon.on("chat_providers", |_| {
        let mut reply = limited_account(86400);
        let limits = &mut reply["provider"]["connections"][2]["limits"];
        let mut week = limits[0].clone();
        week["name"] = json!("weekly");
        limits[0]["percent"] = json!(30);
        limits.as_array_mut().unwrap().push(week);
        reply
    });
    changed(&mut world);
    press_chord(&mut world, "mod+shift+m");
    let said = |part: &str| named(&world, &format!("settings.route-picker.{part}"));
    assert_eq!(
        said("provider.opencode-go.status").as_deref(),
        Some("100% used")
    );
    assert_eq!(
        said("group.opencode-go.detail").as_deref(),
        Some("100% of the week used")
    );
    press(&mut world, Key::Escape);
    send_words(&mut world, "hold");
    let screen = world.screen().to_string();
    assert!(screen.contains("Weekly limit reached until"), "{screen}");
    assert!(sent(&world, "chat_send").is_empty());
}

const FIRST_MODELS: &[&str] = &["a", "anthropic/claude", "opencode-go/glm", "opencode/glm"];

fn not_connected(id: &str) -> World {
    let daemon = attnx();
    connected(&daemon, FIRST_MODELS, ["none"; 3]);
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
fn download_comes_before_the_connection_shortcut_and_leaves_the_message_unsent() {
    let daemon = attnx();
    daemon.on("chat_providers", |_| {
        listed_at(
            "",
            ChatProvider {
                can_install: Some(true),
                version: Some("1.0.0".into()),
                ..without_account("not_installed", "no attnx was found")
            },
        )
    });
    daemon.on("harness_models", |_| {
        message(HarnessModelsResultMessage {
            error: Some("no attnx was found. Refresh models after fixing the harness.".into()),
            ..HarnessModelsResultMessage::new()
        })
    });
    daemon.on("chat_install", |_| {
        message(ChatInstallResultMessage {
            agent: "attnx".into(),
            success: true,
            install: Some(ChatInstall {
                provider: "attnx".into(),
                phase: attn_protocol::ChatInstallPhase::Succeeded,
                ..ChatInstall::default()
            }),
            provider: Some(ChatProvider {
                can_remove: Some(true),
                version: Some("1.0.0".into()),
                ..provider(["none"; 3])
            }),
            ..ChatInstallResultMessage::new()
        })
    });
    let mut world = chat(daemon, chat_session(None), "");
    send_words(&mut world, "first question");
    assert!(shows(&world, &part("install")));
    assert!(!hints(&world).contains("connection"), "{}", hints(&world));
    connected(&world.daemon, FIRST_MODELS, ["none"; 3]);
    press(&mut world, Key::Enter);
    assert_eq!(sent(&world, "chat_install")[0]["agent"], "attnx");
    assert!(hints(&world).contains("connection"));
    assert!(marked(&world).is_none());
    press(&mut world, Key::Escape);
    assert_eq!(composed(&world), "first question");
    assert!(sent(&world, "chat_send").is_empty());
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
    assert!(marked(&world).is_none());
    press(&mut world, Key::Down);
    assert_eq!(marked(&world).as_deref(), Some("OpenAI"));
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
        notice: (success && !text.is_empty()).then(|| text.to_owned()),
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
    connected(&daemon, &["a", "anthropic/claude"], ["none"; 3]);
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
    changed(&mut world);
    let superseded = sent(&world, "chat_providers");
    world.daemon.reply_to(&superseded[0], account(["none"; 3]));
    world.settle();
    paste(&mut world, "sk-ant-early");
    assert_eq!(
        world.screen().get(Target::key(FILTER)).value,
        Some("claude".into())
    );
    let read = sent(&world, "chat_providers");
    world.daemon.reply_to(&read[1], account(["none"; 3]));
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
fn a_drop_during_the_first_read_still_keeps_a_paste_out_of_search() {
    let mut world = waiting_for_connections();
    world.reconnect();
    world.settle();
    let reads = sent(&world, "chat_providers");
    assert_eq!(reads.len(), 2);
    paste(&mut world, "sk-ant-early");
    assert_eq!(
        world.screen().get(Target::key(FILTER)).value.as_deref(),
        Some("")
    );
    world.daemon.reply_to(&reads[1], account(["none"; 3]));
    world.settle();
    paste(&mut world, "sk-ant-retry");
    assert_eq!(focused(&world).as_deref(), Some(FIELD));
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
    assert_eq!(pane(&world, "save"), "Connect");
    let notice =
        "OpenCode accepted the key. It pays for OpenCode Go and, from your balance, for OpenCode.";
    world.daemon.on("set_setting", move |_| check(true, notice));
    connected(&world.daemon, FIRST_MODELS, ["none", "none", "OpenCode Go"]);
    paste(&mut world, "right");
    press(&mut world, Key::Enter);
    changed(&mut world);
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
    assert_eq!(marked(&world).as_deref(), Some("OpenCode Go"));
    assert!(!shows(&world, "settings.route-picker.notice"));
}

#[test]
fn a_pasted_key_without_go_connects_opencode_and_marks_none_of_its_paid_models() {
    let mut world = not_connected("");
    world.daemon.on("set_setting", |_| check(true, ""));
    send_words(&mut world, "hold");
    connected(&world.daemon, FIRST_MODELS, ["none", "none", "OpenCode"]);
    paste(&mut world, "oc_sk_blue");
    press(&mut world, Key::Enter);
    changed(&mut world);
    let status = |world: &World, provider: &str| {
        let key = format!("settings.route-picker.provider.{provider}.status");
        named(world, &key).unwrap()
    };
    assert_eq!(status(&world, "opencode-go"), "Subscribe");
    assert_eq!(status(&world, "opencode"), "balance");
    assert!(shows(&world, "settings.route-picker.group.opencode"));
    assert!(marked(&world).is_none());
    press(&mut world, Key::Enter);
    assert!(models_picked(&world).is_empty());
    press(&mut world, Key::Down);
    press(&mut world, Key::Enter);
    assert_eq!(models_picked(&world), [json!("opencode/glm")]);
}

#[test]
fn a_new_read_of_the_account_leaves_a_person_on_the_pane_of_go_without_a_subscription() {
    let daemon = attnx();
    const MODELS: &[&str] = &["opencode-go/glm", "opencode/glm"];
    offers(&daemon, MODELS);
    connected(&daemon, MODELS, ["ChatGPT", "Anthropic key", "OpenCode"]);
    let mut world = chat(daemon, chat_session(None), "opencode-go/glm");
    press_chord(&mut world, "mod+shift+m");
    press(&mut world, Key::Enter);
    let on_go = |world: &World| {
        let said = "Your key has no OpenCode Go subscription";
        assert_eq!(pane(world, "said"), said);
    };
    on_go(&world);
    changed(&mut world);
    on_go(&world);
    click(&mut world, &format!("{PANE}.remove"));
    let title = "Remove the key for OpenCode Go and OpenCode?";
    assert_eq!(pane(&world, "name"), title);
    changed(&mut world);
    assert_eq!(pane(&world, "name"), title);
    assert!(models_picked(&world).is_empty());
}

#[test]
fn leaving_the_field_discards_its_text_and_an_empty_connect_cannot_remove_a_key() {
    let mut world = not_connected("anthropic/claude");
    world.daemon.on("set_setting", |_| {
        check(false, "studio cannot reach Anthropic. Nothing is saved.")
    });
    send_words(&mut world, "hold");
    paste(&mut world, "test");
    press(&mut world, Key::Enter);
    assert_eq!(pane(&world, "save"), "Connect");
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
    connected(&world.daemon, FIRST_MODELS, ["none", "refused", "none"]);
    changed(&mut world);
    click(&mut world, FIELD);
    paste(&mut world, "replacement");
    press(&mut world, Key::Enter);
    assert_eq!(sets(&world).len(), 2);
    assert_eq!(pane(&world, "save"), "Replace");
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
    assert_eq!(pane(&world, "name"), "OpenCode Go");
    press(&mut world, Key::Escape);
    press(&mut world, Key::Up);
    press(&mut world, Key::Right);
    assert_eq!(pane(&world, "save"), "Asking Anthropic…");
    paste(&mut world, "another");
    press(&mut world, Key::Enter);
    press(&mut world, Key::Escape);
    press(&mut world, Key::Down);
    press(&mut world, Key::Right);
    let held = sent(&world, "set_setting");
    assert_eq!(held.len(), 1);
    world.daemon.reply_to(
        &held[0],
        check(
            false,
            "Anthropic refused this key: Invalid credential. Nothing is saved.",
        ),
    );
    world.settle();
    assert_eq!(focused(&world).as_deref(), Some(FIELD));
    assert!(
        !world
            .screen()
            .to_string()
            .contains("Anthropic refused this key: Invalid credential. Nothing is saved.")
    );
    press(&mut world, Key::Escape);
    press(&mut world, Key::Up);
    assert_eq!(
        pane(&world, "said"),
        "Anthropic refused this key: Invalid credential. Nothing is saved."
    );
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
fn connecting_from_the_model_button_asks_for_a_pick_without_marking_one() {
    let mut world = not_connected("");
    press_chord(&mut world, "mod+shift+m");
    paste(&mut world, "sk-ant-invented");
    world.daemon.on("set_setting", |_| check(true, ""));
    connected(
        &world.daemon,
        FIRST_MODELS,
        ["none", "Anthropic key", "none"],
    );
    press(&mut world, Key::Enter);
    changed(&mut world);
    assert_eq!(
        named(&world, "settings.route-picker.why").as_deref(),
        Some("Choose a model.")
    );
    assert!(marked(&world).is_none());
    press(&mut world, Key::Enter);
    assert!(models_picked(&world).is_empty());
    assert!(sent(&world, "chat_send").is_empty());
}

#[test]
fn connecting_the_chats_own_model_closes_the_picker_and_only_the_next_enter_sends() {
    let mut world = not_connected("anthropic/claude");
    world.daemon.on("set_setting", |_| check(true, ""));
    send_words(&mut world, "my words");
    assert_eq!(focused(&world).as_deref(), Some(FIELD));
    connected(
        &world.daemon,
        FIRST_MODELS,
        ["none", "Anthropic key", "none"],
    );
    paste(&mut world, "made-up");
    press(&mut world, Key::Enter);
    changed(&mut world);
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
            ["ChatGPT (API)", "Anthropic key", "none"],
            "OpenAI",
        ),
        (
            ["ChatGPT", "none", "none"],
            ["ChatGPT", "Anthropic key", "none"],
            "Anthropic",
        ),
    ] {
        if name == "Anthropic" {
            press(&mut world, Key::Left);
            press(&mut world, Key::Down);
            press(&mut world, Key::Right);
        }
        connected(&world.daemon, &["a", "anthropic/c"], lost);
        changed(&mut world);
        assert_eq!(pane(&world, "name"), name);
        assert_eq!(marked(&world).as_deref(), Some(name));
        connected(&world.daemon, &["a", "anthropic/c"], got);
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
        pane(&world, "said").contains("ChatGPT: ada@example.com, on "),
        "{}",
        world.screen()
    );
    press(&mut world, Key::Tab);
    assert_eq!(focused(&world), Some(format!("{PANE}.sign-out")));
    changed(&mut world);
    assert_eq!(focused(&world), Some(format!("{PANE}.sign-out")));
    world.daemon.on("chat_providers", |_| {
        account(["ChatGPT (API)", "none", "none"])
    });
    changed(&mut world);
    assert_eq!(focused(&world), Some(format!("{PANE}.back")));
    press(&mut world, Key::Enter);
    assert_eq!(marked(&world).as_deref(), Some("Model a"));
}

pub(crate) fn openai_key_saved() -> Value {
    message(SettingsUpdatedMessage {
        success: Some(true),
        changed_key: Some("attnx.openai_key".into()),
        ..SettingsUpdatedMessage::new()
    })
}

fn openai(daemon: &Daemon, state: &str, key_set: bool) {
    let states = [state, "none", "none"];
    connected(daemon, &["a"], states);
    let mut account = provider(states);
    account.connections.as_mut().unwrap()[0].key_set = Some(key_set);
    daemon.on("chat_providers", move |r| {
        listed_at(r["host"].as_str().unwrap_or_default(), account.clone())
    });
}

#[test]
fn saving_a_key_under_an_ended_sign_in_waits_for_sign_out_before_showing_models() {
    let daemon = attnx();
    openai(&daemon, "ended", false);
    let mut world = chat(daemon, chat_session(None), "");
    send_words(&mut world, "hold this");
    press(&mut world, Key::Right);
    assert_eq!(pane(&world, "edit"), "Use an API key");
    press(&mut world, Key::Tab);
    press(&mut world, Key::Enter);
    paste(&mut world, "sk-invented");
    world.daemon.on("set_setting", |_| openai_key_saved());
    let ended = ["ended", "none", "none"];
    connected(&world.daemon, &["a"], ended);
    press(&mut world, Key::Enter);
    assert_eq!(
        sets(&world),
        [(json!("attnx.openai_key"), json!("sk-invented"))]
    );
    assert_eq!(focused(&world), Some(format!("{PANE}.sign-in")));
    assert_key_waits_for_sign_out(&world);
    press(&mut world, Key::Tab);
    changed(&mut world);
    assert_key_waits_for_sign_out(&world);
    assert_eq!(focused(&world), Some(format!("{PANE}.sign-out")));
    draft_saves(&mut world);
    assert!(world.runtime_is_at_rest());
    press(&mut world, Key::Enter);
    assert_eq!(focused(&world), Some(format!("{PANE}.cancel")));
    assert!(sent(&world, "chat_sign_out").is_empty());
    confirm_sign_out(&mut world, account(ended));
    assert_eq!(
        named(&world, "settings.route-picker.notice").as_deref(),
        Some("OpenAI accepted the key.")
    );
    assert_eq!(focused(&world).as_deref(), Some(FILTER));
    assert_eq!(
        named(&world, "settings.route-picker.model.0").as_deref(),
        Some("Model a")
    );
    assert!(marked(&world).is_none());
    press(&mut world, Key::Enter);
    assert!(models_picked(&world).is_empty());
    press(&mut world, Key::Escape);
    assert_eq!(composed(&world), "hold this");
    assert!(sent(&world, "chat_send").is_empty());
}

pub(crate) fn assert_key_waits_for_sign_out(world: &World) {
    assert!(pane(world, "said").contains("The ChatGPT sign-in has ended"));
    assert_eq!(
        named(world, "settings.route-picker.notice").as_deref(),
        Some("OpenAI accepted the key. Sign out to use it.")
    );
    assert_eq!(pane(world, "sign-out"), "Sign out and use the key…");
    assert!(!shows(world, "settings.route-picker.models"));
    assert_ne!(
        named(world, "settings.route-picker.why").as_deref(),
        Some("Choose a model.")
    );
}

#[test]
fn a_saved_key_survives_a_failed_account_read_without_a_second_submit() {
    for state in ["ended", "none"] {
        let daemon = attnx();
        openai(&daemon, state, false);
        let mut world = chat(daemon, chat_session(None), "");
        send_words(&mut world, "wait");
        paste(&mut world, "sk-test");
        world.daemon.on("set_setting", |_| openai_key_saved());
        world.daemon.on("chat_providers", move |r| {
            if state == "ended" {
                unavailable(r)
            } else {
                refused()
            }
        });
        press(&mut world, Key::Enter);
        assert_eq!(
            named(&world, "settings.route-picker.notice").as_deref(),
            Some("OpenAI accepted the key.")
        );
        press(&mut world, Key::Enter);
        assert_eq!(sets(&world).len(), 1);
        assert!(sent(&world, "chat_sign_out").is_empty());
        assert!(sent(&world, "chat_sign_in").is_empty());
        if state == "ended" {
            openai(&world.daemon, "ended", true);
            changed(&mut world);
            assert_key_waits_for_sign_out(&world);
        } else {
            openai(&world.daemon, "ChatGPT (API)", true);
            changed(&mut world);
            assert!(shows(&world, "settings.route-picker.model.0"));
            assert!(marked(&world).is_none());
        }
        assert!(sent(&world, "chat_send").is_empty());
    }
}

fn save_on_outpost(before: &str, after: &str, read_first: bool) -> World {
    let daemon = attnx();
    openai(&daemon, before, before == "ended");
    daemon.on("set_setting", |_| ());
    let mut world = chat(daemon, on_outpost(), "");
    reached(&mut world, "reachable");
    press_chord(&mut world, "mod+shift+m");
    paste(&mut world, "sk-test");
    if before == "ended" {
        assert_eq!(pane(&world, "save"), "Replace");
    }
    press(&mut world, Key::Enter);
    let pending = sent(&world, "set_setting").pop().unwrap();
    openai(&world.daemon, after, true);
    if read_first {
        changed(&mut world);
    }
    world.daemon.reply_to(&pending, openai_key_saved());
    world.settle();
    if !read_first {
        changed(&mut world);
    }
    assert!(sent(&world, "chat_sign_out").is_empty());
    world
}

#[test]
fn a_key_check_uses_the_sign_in_on_the_chats_machine_when_the_reply_arrives() {
    for (before, read_first) in [("ChatGPT", true), ("ChatGPT", false), ("ended", false)] {
        let world = save_on_outpost(before, "ended", read_first);
        assert_key_waits_for_sign_out(&world);
        assert!(pane(&world, "said").contains("studio"));
        assert_eq!(focused(&world), Some(format!("{PANE}.sign-in")));
    }
}

#[test]
fn a_saved_key_shows_models_when_the_plan_stands_or_the_key_pays() {
    for (before, after) in [
        ("ended", "ChatGPT (API)"),
        ("ChatGPT", "ChatGPT"),
        ("none", "ChatGPT (API)"),
    ] {
        let world = save_on_outpost(before, after, before == "ended");
        assert_eq!(focused(&world).as_deref(), Some(FILTER));
        assert_eq!(
            named(&world, "settings.route-picker.notice").as_deref(),
            Some("OpenAI accepted the key.")
        );
        assert!(shows(&world, "settings.route-picker.model.0"));
        assert!(marked(&world).is_none());
    }
}

#[test]
fn signing_out_explains_the_price_and_enter_alone_keeps_the_plan() {
    let mut world = picker(&["a"]);
    let plan = || {
        let mut reply = account(["ChatGPT", "none", "none"]);
        reply["provider"]["connections"][0]["key_set"] = json!(true);
        reply
    };
    world.daemon.on("chat_providers", move |_| plan());
    changed(&mut world);
    press_chord(&mut world, "mod+e");
    assert!(pane(&world, "said").contains("unused while you are signed in"));
    press(&mut world, Key::Tab);
    press(&mut world, Key::Enter);
    assert!(
        pane(&world, "name").starts_with("Sign out of ChatGPT on "),
        "{}",
        world.screen()
    );
    assert_eq!(
        pane(&world, "said"),
        "GPT models stop using your ChatGPT account here. Chats that use one go on with ChatGPT (API), which costs money for each answer."
    );
    assert_eq!(focused(&world), Some(format!("{PANE}.cancel")));
    press(&mut world, Key::Enter);
    assert!(sent(&world, "chat_sign_out").is_empty());
    press(&mut world, Key::Tab);
    press(&mut world, Key::Enter);
    confirm_sign_out(&mut world, plan());
    assert!(pane(&world, "said").contains("API key: Set. Pays for GPT models."));
}

fn confirm_sign_out(world: &mut World, mut reply: Value) {
    press(world, Key::Tab);
    reply["sign_out"] = json!(flow("sign-out", "waiting"));
    world.daemon.on("chat_sign_out", move |_| reply.clone());
    world.daemon.on("attach_session", attached);
    world.daemon.on("chat_sign_in_answer", |_| {
        flow_result("sign-out", "signed_out")
    });
    press(world, Key::Enter);
    assert_eq!(sent(world, "chat_sign_out").len(), 1);
    shell_bound_as(world, None, "attnx");
    connected(&world.daemon, &["a"], ["ChatGPT (API)", "none", "none"]);
    ran_attnx(world, "sign-out");
}

#[test]
fn removing_a_key_names_its_machines_and_only_the_second_button_sends_an_empty_value() {
    let daemon = attnx();
    offers(&daemon, &["a", "opencode-go/glm"]);
    let mut world = chat(daemon, chat_session(None), "opencode-go/glm");
    reached(&mut world, "reachable");
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(
            [
                ("new_chat_harness".into(), "attnx".into()),
                ("new_chat_model".into(), "opencode-go/glm".into()),
            ]
            .into(),
        ),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    press_chord(&mut world, "mod+shift+m");
    press_chord(&mut world, "mod+e");
    press(&mut world, Key::Tab);
    press(&mut world, Key::Tab);
    press(&mut world, Key::Enter);
    assert_eq!(
        pane(&world, "name"),
        "Remove the key for OpenCode Go and OpenCode?"
    );
    let here = if attn_testkit::mac() {
        "this Mac"
    } else {
        "this machine"
    };
    assert_eq!(
        pane(&world, "said"),
        format!(
            "The key stops working in attn on {here} and studio. Chats on its models stop until you choose another model. New chats start on Model glm. The key itself stays valid at OpenCode Go and OpenCode."
        )
    );
    assert_eq!(focused(&world), Some(format!("{PANE}.cancel")));
    press(&mut world, Key::Enter);
    assert!(sets(&world).is_empty());
    press(&mut world, Key::Tab);
    press(&mut world, Key::Tab);
    press(&mut world, Key::Enter);
    press_chord(&mut world, "shift+tab");
    world.daemon.on("set_setting", |_| check(true, ""));
    connected(
        &world.daemon,
        &["a", "opencode-go/glm"],
        ["ChatGPT", "Anthropic key", "none"],
    );
    press(&mut world, Key::Enter);
    assert_eq!(sets(&world), [(json!("attnx.opencode_key"), json!(""))]);
    assert_eq!(pane(&world, "said"), "Not connected");
    press(&mut world, Key::Escape);
    press(&mut world, Key::Escape);
    assert!(chip(&world).ends_with("OpenCode Go"));
}

fn flow(command: &str, phase: &str) -> ChatSignIn {
    ChatSignIn {
        provider: "attnx".into(),
        flow: format!("{command}/abc"),
        phase: attn_protocol::ChatSignInPhase::from_wire(phase),
        command: (phase == "waiting").then(|| vec!["attnx".into(), command.into()]),
        message: (phase == "succeeded").then(|| "ada@example.com".into()),
        ..ChatSignIn::default()
    }
}

fn flow_result(command: &str, phase: &str) -> Value {
    message(ChatSignInResultMessage {
        sign_in: Some(flow(command, phase)),
        success: true,
        ..ChatSignInResultMessage::new()
    })
}

fn ran_attnx(world: &mut World, command: &str) {
    world.daemon.emit_frame(output_frame_to(
        "rt-sign",
        1,
        &ran(&format!("attnx {command}"), ""),
    ));
    world.settle();
}

fn signing_in(host: Option<&str>, id: &str) -> World {
    let daemon = attnx();
    connected(&daemon, &["a", "anthropic/c"], ["none"; 3]);
    daemon.on("chat_sign_in", |_| flow_result("sign-in", "waiting"));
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

fn signed_in(world: &mut World, keys: [&'static str; 3]) {
    ran_attnx(world, "sign-in");
    connected(
        &world.daemon,
        &["a", "anthropic/c"],
        ["ChatGPT", keys[1], keys[2]],
    );
    if keys[0] == "ChatGPT (API)" {
        world.daemon.on("chat_providers", |r| {
            let mut plan = provider(["ChatGPT", "none", "none"]);
            plan.connections.as_mut().unwrap()[0].key_set = Some(true);
            listed_at(r["host"].as_str().unwrap_or_default(), plan)
        });
    }
    let held = sent(world, "chat_sign_in_answer");
    assert_eq!(held.len(), 1);
    world
        .daemon
        .reply_to(&held[0], flow_result("sign-in", "succeeded"));
    world.settle();
}

#[test]
fn accepting_an_openai_key_keeps_the_sign_in_terminal_at_home_and_away() {
    keeps_sign_in(["ChatGPT (API)", "none", "none"]);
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
        connected(&world.daemon, &["a", "anthropic/c"], key);
        changed(&mut world);
        assert_eq!(slots(&world, "rt-sign"), 1);
        assert_eq!(focused(&world), focus);
        assert!(sent(&world, "chat_sign_in_answer").is_empty());
        assert!(sent(&world, "unregister").is_empty());
        signed_in(&mut world, key);
        assert_eq!(slots(&world, "rt-sign"), 0);
        assert_eq!(
            named(&world, "settings.route-picker.why").as_deref(),
            Some("Choose a model.")
        );
        assert!(
            named(&world, "settings.route-picker.notice")
                .is_some_and(|s| s.contains("as ada@example.com. ChatGPT pays."))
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
    signed_in(&mut world, ["none"; 3]);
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
            connected(&world.daemon, FIRST_MODELS, ["ChatGPT", "none", "none"]);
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
        connected(
            &world.daemon,
            FIRST_MODELS,
            ["ChatGPT", "Anthropic key", "none"],
        );
        world
            .daemon
            .reply_to(&sent(&world, "set_setting")[0], check(true, ""));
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
        connected(&daemon, &["a", "anthropic/claude"], ["none"; 3]);
        daemon.on("chat_sign_in", |_| flow_result("sign-in", "waiting"));
        daemon.on("chat_sign_in_answer", |_| ());
        daemon.on("attach_session", attached);
        daemon.on("set_setting", |_| ());
        let mut model = idle();
        let id = if key { "anthropic/claude" } else { "openai/a" };
        model["model"] = json!({"harness":"attnx","model":id});
        let mut world = waiting_on(daemon, model);
        world.gesture(|app| app.resize((1800.0, 900.0)));
        world.settle();
        let [x, y, w, h] = world.screen().bounds(Target::key(COMPOSER)).unwrap();
        press(&mut world, Key::Enter);
        if key {
            paste(&mut world, "fake");
        }
        press(&mut world, Key::Enter);
        if !key {
            shell_bound_as(&mut world, None, "attnx");
            ran_attnx(&mut world, "sign-in");
        }
        assert!(shows(&world, FILTER));
        world.gesture(|app| app.click_at((x + w / 2.0, y + h / 2.0)));
        world.settle();
        assert!(!shows(&world, FILTER));
        let after = focused(&world);
        assert_eq!(after.as_deref(), Some(COMPOSER), "{}", world.screen());
        world.input_at_rest(|app| app.type_text("now in c"));
        let keys = if key {
            ["none", "Anthropic key", "none"]
        } else {
            ["ChatGPT", "none", "none"]
        };
        connected(&world.daemon, &["a", "anthropic/claude"], keys);
        let (cmd, result) = if key {
            ("set_setting", check(true, ""))
        } else {
            ("chat_sign_in_answer", flow_result("sign-in", "succeeded"))
        };
        world.daemon.reply_to(&sent(&world, cmd)[0], result);
        world.settle();
        assert_eq!(composed(&world), "now in c");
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
        check(
            false,
            "Anthropic refused this key: Invalid credential. Nothing is saved.",
        ),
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
        press(&mut world, Key::Down);
        press(&mut world, Key::Right);
        if editing {
            paste(&mut world, "fake");
        }
        connected(
            &world.daemon,
            FIRST_MODELS,
            ["none", "Anthropic key", "none"],
        );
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
    connected(
        &daemon,
        &["a", "anthropic/c"],
        ["ended", "Anthropic key", "none"],
    );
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
    assert!(chip(&world).ends_with("Model a · high · ChatGPT"));
    assert!(!shows(&world, FILTER));
    send_words(&mut world, "hold");
    assert_eq!(focused(&world), Some(format!("{PANE}.sign-in")));
    assert_eq!(pane(&world, "sign-out"), "Sign out and use the key…");
    assert!(sent(&world, "chat_send").is_empty());
    assert!(models_picked(&world).is_empty());
}

#[test]
fn the_composer_offers_the_last_pick_for_new_chats_and_takes_a_yes_back() {
    let daemon = attnx();
    offers(&daemon, &["a", "b"]);
    let mut world = chat(daemon, chat_session(None), "");
    let kept = std::sync::Mutex::new(serde_json::Map::new());
    world.daemon.on("set_setting", move |asked| {
        let mut kept = kept.lock().unwrap();
        let key = asked["key"].as_str().unwrap().to_owned();
        kept.insert(key, asked["value"].clone());
        json!({
            "event": "settings_updated",
            "request_id": asked["request_id"],
            "success": true,
            "profile_id": asked["profile_id"],
            "changed_key": asked["key"],
            "settings": *kept,
        })
    });
    let offer = |world: &World| {
        let said = named(world, "tile.c.chat.start-offer.said")?;
        Some((said, named(world, "tile.c.chat.start-offer.act")?))
    };
    let asked = Some(("Use this model for new chats?".into(), "Yes".into()));
    let answer = |world: &mut World| {
        press_chord(world, "shift+tab");
        assert_eq!(
            focused(world).as_deref(),
            Some("tile.c.chat.start-offer.act")
        );
        press(world, Key::Text(" ".into()));
        assert_eq!(focused(world).as_deref(), Some("tile.c.chat.composer"));
    };
    send_words(&mut world, "waiting");
    for (n, id) in [(2, "a"), (3, "b")] {
        if n == 2 {
            press(&mut world, Key::Right);
            press(&mut world, Key::Right);
            press(&mut world, Key::Down);
        } else {
            press_chord(&mut world, "mod+shift+m");
            press(&mut world, Key::Down);
        }
        press(&mut world, Key::Enter);
        let picked = format!("openai/{id}");
        assert_eq!(sent(&world, "chat_model").last().unwrap()["effort"], "high");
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
        assert_eq!(offer(&world), asked);
        assert!(sets(&world).is_empty());
    }
    answer(&mut world);
    assert_eq!(
        sets(&world),
        [
            (json!("new_chat_harness"), json!("attnx")),
            (json!("new_chat_model"), json!("openai/b")),
            (json!("new_chat_effort"), json!("high"))
        ]
    );
    let taken = Some(("New chats use this model".into(), "Undo".into()));
    assert_eq!(offer(&world), taken);
    answer(&mut world);
    assert_eq!(
        sets(&world)[3..],
        [
            (json!("new_chat_harness"), json!("")),
            (json!("new_chat_model"), json!("")),
            (json!("new_chat_effort"), json!(""))
        ]
    );
    assert_eq!(offer(&world), asked);
    answer(&mut world);
    assert_eq!(offer(&world), taken);
    assert_eq!(composed(&world), "waiting");
    assert!(sent(&world, "chat_send").is_empty());
    let mut state = idle();
    state["model"] = json!({"harness":"attnx","model":"openai/b","effort":"high"});
    let next = json!([{"_tag":"user","id":"u4","entry":4,"text":"waiting"}]);
    emit(&mut world, 4, true, timeline(next, state));
    assert_eq!(offer(&world), None);
}

fn refuse_send(world: &mut World, kind: &str) {
    let request = world.daemon.sent_of("chat_send").remove(0);
    let (text, details, steps) = match kind {
        "model_not_offered" => (
            "This model is not available.",
            "openai/a is no longer offered. Choose another model.",
            vec![attn_protocol::ChatFailureStep::ChooseModel],
        ),
        "key_refused" => (
            "There is no API key that the provider accepts.",
            "Anthropic refused the key. Replace it in Settings → Chat.",
            vec![attn_protocol::ChatFailureStep::Connect],
        ),
        "storage_failed" => (
            "attn could not save this chat.",
            "disk full",
            vec![
                attn_protocol::ChatFailureStep::Retry,
                attn_protocol::ChatFailureStep::Details,
            ],
        ),
        _ => panic!("unknown refusal: {kind}"),
    };
    world.daemon.reply_to(
        &request,
        attn_protocol::ChatResultMessage {
            success: false,
            failure: Some(attn_protocol::ChatFailure {
                kind: attn_protocol::ChatFailureKind::from_wire(kind),
                text: text.into(),
                details: Some(details.into()),
                steps,
                ..Default::default()
            }),
            ..attn_protocol::ChatResultMessage::new()
        },
    );
    world.settle();
}

#[test]
fn a_no_model_refusal_opens_the_picker_while_the_first_connection_read_is_pending() {
    for (session, first) in [
        (chat_session(None), "none"),
        (on_outpost(), "ChatGPT (API)"),
    ] {
        let daemon = attnx();
        let states = [first, "none", "none"];
        connected(&daemon, FIRST_MODELS, states);
        daemon.on("chat_providers", |_| ());
        daemon.on("chat_send", |_| {
            json!({"event": "chat_result", "success": false, "failure": {
                "kind": "model_not_offered", "text": "This model is not available.",
                "details": "Choose a model for this chat", "steps": ["choose_model"]
            }})
        });
        let host = session.host.clone().unwrap_or_default();
        let mut world = start_as(
            daemon,
            Session {
                agent: "attnx".into(),
                ..session
            },
        );
        let mut state = idle();
        state["model"] = json!({"harness":"attnx", "model":""});
        emit(&mut world, 1, true, timeline(json!([]), state));
        let read = sent(&world, "chat_providers")[0].clone();
        send_words(&mut world, "first question");
        assert_eq!(focused(&world).as_deref(), Some(FILTER));
        assert_eq!(
            named(&world, "settings.route-picker.why").as_deref(),
            Some("Reading your connections…")
        );
        assert!(!shows(&world, "notice.text"));
        draft_saves(&mut world);
        assert!(world.runtime_is_at_rest());
        press(&mut world, Key::Enter);
        assert!(models_picked(&world).is_empty());
        world
            .daemon
            .reply_to(&read, listed_at(&host, provider(states)));
        world.settle();
        assert_eq!(
            named(&world, "settings.route-picker.why").as_deref(),
            Some("Choose a model to send your message.")
        );
        assert!(marked(&world).is_none());
        press(&mut world, Key::Down);
        assert_eq!(marked(&world).as_deref(), Some("OpenAI"));
        press(&mut world, Key::Escape);
        assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
        assert_eq!(composed(&world), "first question");
        assert!(!shows(&world, "notice.text"));
        assert_eq!(sent(&world, "chat_send").len(), 1);
    }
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
    connected(
        &world.daemon,
        &["a", "anthropic/claude"],
        ["ChatGPT", "refused", "none"],
    );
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
        .reply_to(&check, account(["ChatGPT", "refused", "none"]));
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

fn a_press_as_the_chat_ends_leaves_the_route_picker(in_key_field: bool) {
    let mut world = not_connected("");
    let [x, y, w, h] = world.screen().bounds(Target::key(COMPOSER)).unwrap();
    send_words(&mut world, "read this");
    let field = if in_key_field {
        paste(&mut world, "sk-ant-copper");
        FIELD
    } else {
        FILTER
    };
    assert_eq!(focused(&world).as_deref(), Some(field));
    world.gesture_while_daemon_sends(
        SessionUnregisteredMessage {
            session: chat_session(None),
            ..SessionUnregisteredMessage::new()
        },
        |app| app.click_at((x + w / 2.0, y + h / 2.0)),
    );
    assert!(!shows(&world, FILTER), "{}", world.screen());
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
}

#[test]
fn a_press_as_the_chat_ends_leaves_the_route_pickers_search() {
    a_press_as_the_chat_ends_leaves_the_route_picker(false);
}

#[test]
fn a_press_as_the_chat_ends_leaves_the_route_pickers_key_field() {
    a_press_as_the_chat_ends_leaves_the_route_picker(true);
}
