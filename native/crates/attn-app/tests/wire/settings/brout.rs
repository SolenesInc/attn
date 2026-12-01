use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use attn_protocol::{
    BroutDocument, BroutResultMessage, BroutTestResult, InitialStateMessage, Profile,
    SettingsUpdatedMessage,
};
use attn_testkit::{Daemon, Request, Target, World, message};
use rune::Key;
use serde_json::{Value, json};

use super::{click, nav, open, press, rest, retype, value};

const SERVING: &str = "serving 127.0.0.1:7979";
const KEY: &str = "sk-live-4f7a9c2e";
const HEADER: &str = "hv-team-91b2";
const NAV: &str = "settings.nav.decision";

type Stored = Arc<Mutex<BTreeMap<String, String>>>;

/// A typesafe provider routed first, and a gateway provider with a header, both with their
/// secrets set.
fn two_providers() -> Value {
    json!({
        "routing": ["typesafe/jev-latest", "gateway/gpt-6-luna"],
        "providers": {
            "typesafe": {"api_key": true},
            "gateway": {
                "protocol": "openai",
                "base_url": "https://gateway.example.com/openai",
                "headers": {"x-api-key": true}
            }
        }
    })
}

fn kept(doc: &Value) -> Value {
    let mut doc = doc.clone();
    if let Some(providers) = doc["providers"].as_object_mut() {
        for provider in providers.values_mut() {
            if provider.get("api_key").is_some() {
                provider["api_key"] = json!(true);
            }
            if let Some(headers) = provider.get_mut("headers").and_then(Value::as_object_mut) {
                for value in headers.values_mut() {
                    *value = json!(true);
                }
            }
        }
    }
    doc
}

fn settings_of(doc: &Value) -> Vec<(String, String)> {
    let routed = doc["routing"].as_array().is_some_and(|r| !r.is_empty());
    let secret = doc.to_string().contains("true");
    vec![
        ("brout.config".into(), kept(doc).to_string()),
        (
            "brout.secrets".into(),
            if secret { "set (keychain)" } else { "" }.into(),
        ),
        (
            "brout.state".into(),
            if routed {
                SERVING
            } else {
                "off: no routing entry"
            }
            .into(),
        ),
    ]
}

/// A home that keeps brout's document as the real one does: an apply `refuse` passes is stored
/// with `true` for each secret, broadcast, and answered with the stored document; one it turns
/// down is answered with its field and words. Each test answers 200, but 401 for gateway's.
fn home(
    doc: Option<Value>,
    refuse: impl Fn(&Value) -> Option<(&'static str, &'static str)> + Send + 'static,
) -> (Daemon, Stored) {
    let mut settings: BTreeMap<String, String> =
        BTreeMap::from([("attention_supervisor".into(), "true".into())]);
    if let Some(doc) = &doc {
        settings.extend(settings_of(doc));
    }
    let stored: Stored = Arc::new(Mutex::new(settings));
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![Profile {
            id: "work".into(),
            name: "Work".into(),
            ..Profile::default()
        }]),
        settings: Some(stored.lock().unwrap().clone()),
        ..InitialStateMessage::new()
    });
    let kept_settings = stored.clone();
    daemon.on("brout_apply", move |r: &Request| -> Vec<Value> {
        let doc: Value = serde_json::from_str(r["document"].as_str().unwrap()).unwrap();
        let request_id = r["request_id"].as_str().unwrap().to_owned();
        if let Some((field, why)) = refuse(&doc) {
            return vec![message(BroutResultMessage {
                request_id,
                success: false,
                error: Some(why.into()),
                field: Some(field.into()),
                ..BroutResultMessage::new()
            })];
        }
        let mut settings = kept_settings.lock().unwrap();
        settings.extend(settings_of(&doc));
        vec![
            message(BroutResultMessage {
                request_id,
                success: true,
                apply: Some(BroutDocument {
                    document: kept(&doc).to_string(),
                    ..BroutDocument::default()
                }),
                ..BroutResultMessage::new()
            }),
            broadcast(&settings),
        ]
    });
    daemon.on("brout_test", |r: &Request| {
        let model = r["model"].as_str().unwrap().to_owned();
        let failing = model.starts_with("gateway/");
        let error = failing.then(|| format!("{model} answered 401: invalid API key"));
        message(BroutResultMessage {
            request_id: r["request_id"].as_str().unwrap().to_owned(),
            success: true,
            test: Some(BroutTestResult {
                model,
                status: if failing { 401 } else { 200 },
                error,
                duration_ms: 180,
            }),
            ..BroutResultMessage::new()
        })
    });
    (daemon, stored)
}

/// The settings every client hears after an apply. The scripted daemon names the request it
/// answers on everything it sends back, so this says it succeeded, as an answer would.
fn broadcast(settings: &BTreeMap<String, String>) -> Value {
    message(SettingsUpdatedMessage {
        settings: Some(settings.clone()),
        success: Some(true),
        ..SettingsUpdatedMessage::new()
    })
}

fn accepting(doc: Option<Value>) -> (Daemon, Stored) {
    home(doc, |_| None)
}

fn on_decision(world: &mut World) {
    open(world);
    click(world, NAV);
}

fn applies(world: &World) -> Vec<Value> {
    world
        .daemon
        .sent_of("brout_apply")
        .iter()
        .map(|r| {
            if r["format"] == "toml" {
                json!({"toml": r["document"]})
            } else {
                serde_json::from_str(r["document"].as_str().unwrap()).unwrap()
            }
        })
        .collect()
}

fn tests_sent(world: &World) -> Vec<String> {
    world
        .daemon
        .sent_of("brout_test")
        .iter()
        .map(|r| r["model"].as_str().unwrap().to_owned())
        .collect()
}

fn shows(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn named(world: &World, key: &str) -> String {
    world
        .screen()
        .find(Target::key(key))
        .and_then(|n| n.name)
        .unwrap_or_else(|| panic!("{key} is not on screen"))
}

/// Whether any element of the dialog names or holds `secret`.
fn anywhere(world: &World, secret: &str) -> bool {
    world
        .screen()
        .descendants(Target::key("settings-dialog"))
        .iter()
        .any(|n| {
            [&n.name, &n.value, &n.description]
                .into_iter()
                .flatten()
                .any(|s| s.contains(secret))
        })
}

/// The words a field says above its control: its label and its note.
fn said(world: &World, key: &str) -> Vec<String> {
    world
        .screen()
        .descendants(Target::key(format!("{key}.label")))
        .into_iter()
        .filter_map(|n| n.name)
        .collect()
}

fn typed(world: &mut World, key: &str, text: &str) {
    click(world, key);
    world.gesture(|app| app.type_text(text));
}

#[test]
fn the_decision_page_is_in_settings_only_while_the_attention_supervisor_is_on() {
    let (daemon, stored) = accepting(None);
    stored
        .lock()
        .unwrap()
        .insert("attention_supervisor".into(), "false".into());
    let daemon = daemon.state(InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![Profile {
            id: "work".into(),
            name: "Work".into(),
            ..Profile::default()
        }]),
        settings: Some(stored.lock().unwrap().clone()),
        ..InitialStateMessage::new()
    });
    let mut world = World::start(daemon);
    open(&mut world);
    assert!(
        !nav(&world).contains(&"Decision".to_owned()),
        "{:?}",
        nav(&world)
    );

    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(BTreeMap::from([(
            "attention_supervisor".into(),
            "true".into(),
        )])),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    assert!(
        nav(&world).contains(&"Decision".to_owned()),
        "{:?}",
        nav(&world)
    );
    click(&mut world, NAV);
    assert_eq!(
        named(&world, "settings.heading"),
        "Decision",
        "the page is open"
    );
    assert!(shows(&world, "settings.brout.providers.empty"));
    assert!(shows(&world, "settings.brout.import"));
    rest(&mut world);
}

#[test]
fn the_attention_supervisor_says_which_model_it_decides_with() {
    let (daemon, _) = accepting(None);
    let mut world = World::start(daemon);
    open(&mut world);
    click(&mut world, "settings.nav.experimental");
    assert!(
        named(&world, "settings.brout.decides")
            .ends_with("your harness's model, while Decision has no routing entry")
    );
    assert!(
        !shows(&world, "settings.brout.state"),
        "brout's state is on the Decision page"
    );

    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(
            [("attention_supervisor".to_owned(), "true".to_owned())]
                .into_iter()
                .chain(settings_of(&two_providers()))
                .collect(),
        ),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    assert!(
        named(&world, "settings.brout.decides").ends_with("the decision model typesafe/jev-latest")
    );
    rest(&mut world);
}

#[test]
fn adding_a_provider_sends_its_typed_secrets_once_and_the_app_lets_go_of_them() {
    let (daemon, _) = accepting(Some(
        json!({"routing": ["typesafe/jev-latest"], "providers": {"typesafe": {"api_key": true}}}),
    ));
    let mut world = World::start(daemon);
    on_decision(&mut world);

    click(&mut world, "settings.brout.add-provider");
    world.gesture(|app| app.type_text("gateway"));
    click(&mut world, "settings.brout.editor.protocol.openai");
    typed(
        &mut world,
        "settings.brout.editor.base-url",
        "https://gateway.example.com/openai",
    );
    typed(&mut world, "settings.brout.editor.api-key", KEY);
    typed(&mut world, "settings.brout.editor.header-name", "x-api-key");
    typed(&mut world, "settings.brout.editor.header-value", HEADER);
    press(&mut world, Key::Enter);
    assert!(applies(&world).is_empty(), "typing sends nothing");
    click(&mut world, "settings.brout.editor.save");

    assert_eq!(
        applies(&world),
        [json!({
            "routing": ["typesafe/jev-latest"],
            "providers": {
                "typesafe": {"api_key": true},
                "gateway": {
                    "protocol": "openai",
                    "base_url": "https://gateway.example.com/openai",
                    "api_key": KEY,
                    "headers": {"x-api-key": HEADER}
                }
            }
        })]
    );
    assert!(
        !shows(&world, "settings.brout.editor.name"),
        "the editor closed"
    );
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("settings.brout.add-provider"),
        "the focus stays on the page, not on the dialog the editor left"
    );
    assert!(
        named(&world, "settings.brout.provider.gateway.about")
            .ends_with("openai   https://gateway.example.com/openai   key and x-api-key set")
    );
    assert!(!anywhere(&world, KEY));
    assert!(!anywhere(&world, HEADER));
    click(&mut world, "settings.brout.provider.gateway.edit");
    assert_eq!(value(&world, "settings.brout.editor.api-key"), "");
    assert_eq!(value(&world, "settings.brout.editor.header.x-api-key"), "");
    rest(&mut world);
}

#[test]
fn editing_a_provider_without_touching_its_secrets_keeps_them() {
    let (daemon, _) = accepting(Some(two_providers()));
    let mut world = World::start(daemon);
    on_decision(&mut world);

    click(&mut world, "settings.brout.provider.typesafe.edit");
    assert_eq!(
        said(&world, "settings.brout.editor.api-key"),
        ["API key", "Set"]
    );
    click(&mut world, "settings.brout.editor.save");

    let sent = applies(&world);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["providers"]["typesafe"], json!({"api_key": true}));
    assert_eq!(
        sent[0]["providers"]["gateway"],
        two_providers()["providers"]["gateway"]
    );
    rest(&mut world);
}

#[test]
fn changing_a_base_url_asks_for_the_secrets_again_and_sends_none_kept() {
    let (daemon, _) = accepting(Some(two_providers()));
    let mut world = World::start(daemon);
    on_decision(&mut world);

    click(&mut world, "settings.brout.provider.gateway.edit");
    retype(
        &mut world,
        "settings.brout.editor.base-url",
        "https://other.example.com",
    );
    assert_eq!(
        named(&world, "settings.brout.editor.base-url.error"),
        "The base URL changed. Paste this provider's secrets again."
    );
    click(&mut world, "settings.brout.editor.save");
    assert!(
        applies(&world).is_empty(),
        "a kept secret would go to another server"
    );

    typed(&mut world, "settings.brout.editor.header.x-api-key", HEADER);
    assert!(!shows(&world, "settings.brout.editor.base-url.error"));
    click(&mut world, "settings.brout.editor.save");
    let sent = applies(&world);
    assert_eq!(
        sent,
        [json!({
            "routing": ["typesafe/jev-latest", "gateway/gpt-6-luna"],
            "providers": {
                "typesafe": {"api_key": true},
                "gateway": {
                    "protocol": "openai",
                    "base_url": "https://other.example.com",
                    "headers": {"x-api-key": HEADER}
                }
            }
        })]
    );
    rest(&mut world);
}

#[test]
fn moving_a_routing_entry_applies_the_new_order_and_tests_each_entry() {
    let (daemon, _) = accepting(Some(two_providers()));
    let mut world = World::start(daemon);
    on_decision(&mut world);

    click(&mut world, "settings.brout.route.0.down");

    assert_eq!(
        applies(&world)
            .iter()
            .map(|d| d["routing"].clone())
            .collect::<Vec<_>>(),
        [json!(["gateway/gpt-6-luna", "typesafe/jev-latest"])]
    );
    assert_eq!(
        tests_sent(&world),
        ["gateway/gpt-6-luna", "typesafe/jev-latest"]
    );
    assert_eq!(
        named(&world, "settings.brout.route.0"),
        "gateway/gpt-6-luna"
    );
    assert_eq!(
        named(&world, "settings.brout.route.0.subtitle"),
        "✗ gateway/gpt-6-luna answered 401: invalid API key"
    );
    assert_eq!(
        named(&world, "settings.brout.route.1.subtitle"),
        "✓ answered in 0.18 s"
    );
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("settings.brout.route.1.up"),
        "the focus follows the entry it moved, onto the arrow it can still take"
    );
    rest(&mut world);
}

#[test]
fn adding_a_routing_entry_keeps_the_focus_in_the_add_field_for_the_next_one() {
    let (daemon, _) = accepting(Some(two_providers()));
    let mut world = World::start(daemon);
    on_decision(&mut world);

    typed(&mut world, "settings.brout.route-add", "gateway/gpt-6-mini");
    press(&mut world, Key::Enter);

    assert_eq!(
        applies(&world).last().map(|doc| doc["routing"].clone()),
        Some(json!([
            "typesafe/jev-latest",
            "gateway/gpt-6-luna",
            "gateway/gpt-6-mini"
        ]))
    );
    assert_eq!(
        named(&world, "settings.brout.route.2"),
        "gateway/gpt-6-mini"
    );
    assert_eq!(value(&world, "settings.brout.route-add"), "");
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("settings.brout.route-add")
    );
    rest(&mut world);
}

#[test]
fn test_all_asks_each_routing_entry_and_shows_each_answer_on_its_row() {
    let (daemon, _) = accepting(Some(two_providers()));
    let mut world = World::start(daemon);
    on_decision(&mut world);

    click(&mut world, "settings.brout.test-all");

    assert_eq!(
        tests_sent(&world),
        ["typesafe/jev-latest", "gateway/gpt-6-luna"]
    );
    assert!(applies(&world).is_empty());
    assert_eq!(
        named(&world, "settings.brout.route.0.subtitle"),
        "✓ answered in 0.18 s"
    );
    assert_eq!(
        named(&world, "settings.brout.route.1.subtitle"),
        "✗ gateway/gpt-6-luna answered 401: invalid API key"
    );
    rest(&mut world);
}

#[test]
fn removing_a_routed_provider_confirms_then_removes_it_with_its_routing_entries_in_one_apply() {
    let (daemon, _) = accepting(Some(two_providers()));
    let mut world = World::start(daemon);
    on_decision(&mut world);

    click(&mut world, "settings.brout.provider.gateway.remove");
    assert!(applies(&world).is_empty(), "the first press only asks");
    assert!(
        named(&world, "settings.brout.provider.gateway.confirm").contains("gateway/gpt-6-luna")
    );
    assert_eq!(
        named(&world, "settings.brout.provider.gateway.remove"),
        "Remove with 1 routing entry"
    );
    click(&mut world, "settings.brout.provider.gateway.remove");

    assert_eq!(
        applies(&world),
        [json!({
            "routing": ["typesafe/jev-latest"],
            "providers": {"typesafe": {"api_key": true}}
        })]
    );
    assert!(!shows(&world, "settings.brout.provider.gateway"));
    rest(&mut world);
}

#[test]
fn import_config_toml_sends_the_files_text_and_names_the_host_fields_left_out() {
    let (daemon, stored) = accepting(None);
    let dir = std::env::temp_dir().join(format!("attn-brout-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    let text = "listen = \"127.0.0.1:7979\"\nrouting = [\"typesafe/jev-latest\"]\n\n[providers.typesafe]\napi_key = \"ts-1\"\n";
    std::fs::write(&path, text).unwrap();
    daemon.on("brout_apply", move |r: &Request| -> Vec<Value> {
        let doc = json!({"routing": ["typesafe/jev-latest"], "providers": {"typesafe": {"api_key": "ts-1"}}});
        let mut settings = stored.lock().unwrap();
        settings.extend(settings_of(&doc));
        vec![
            message(BroutResultMessage {
                request_id: r["request_id"].as_str().unwrap().to_owned(),
                success: true,
                apply: Some(BroutDocument {
                    document: kept(&doc).to_string(),
                    ignored: Some(vec!["listen".into()]),
                    ..BroutDocument::default()
                }),
                ..BroutResultMessage::new()
            }),
            broadcast(&settings),
        ]
    });
    let mut world = World::start(daemon);
    on_decision(&mut world);

    click(&mut world, "settings.brout.import");
    assert!(world.file_dialog().is_some());
    world.answer_file_dialog(Some(path.to_str().unwrap()));
    world.settle();

    let sent = world.daemon.sent_of("brout_apply");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["format"], "toml");
    assert_eq!(sent[0]["document"], text);
    assert_eq!(
        named(&world, "settings.brout.ignored"),
        "Left out listen: it belongs to brout serve, not to the document."
    );
    assert_eq!(tests_sent(&world), ["typesafe/jev-latest"]);
    assert!(
        !shows(&world, "settings.brout.import"),
        "Import is for the empty page"
    );
    std::fs::remove_dir_all(&dir).unwrap();
    rest(&mut world);
}

#[test]
fn a_refusal_with_a_field_shows_under_that_field() {
    let (daemon, _) = home(Some(two_providers()), |doc| {
        if doc["providers"]["gateway"]["protocol"] == "systemone" {
            return Some((
                "providers.gateway.base_url",
                "providers.gateway needs base_url; a custom systemone provider has no default",
            ));
        }
        let routing = doc["routing"].as_array().unwrap();
        (routing.len() == 3).then_some((
            "routing[2]",
            "routing entry \"gatewy/gpt-6-luna\" names provider \"gatewy\", which has no [providers.gatewy] section",
        ))
    });
    let mut world = World::start(daemon);
    on_decision(&mut world);

    typed(&mut world, "settings.brout.route-add", "gatewy/gpt-6-luna");
    press(&mut world, Key::Enter);
    assert!(named(&world, "settings.brout.route-add.error").contains("names provider \"gatewy\""));
    assert_eq!(
        value(&world, "settings.brout.route-add"),
        "gatewy/gpt-6-luna"
    );
    assert!(
        tests_sent(&world).is_empty(),
        "a refused apply tests nothing"
    );

    click(&mut world, "settings.brout.provider.gateway.edit");
    click(&mut world, "settings.brout.editor.protocol.systemone");
    typed(&mut world, "settings.brout.editor.header.x-api-key", HEADER);
    retype(&mut world, "settings.brout.editor.base-url", "");
    click(&mut world, "settings.brout.editor.save");
    assert_eq!(
        named(&world, "settings.brout.editor.base-url.error"),
        "providers.gateway needs base_url; a custom systemone provider has no default"
    );
    assert!(
        shows(&world, "settings.brout.editor.name"),
        "the editor stays open"
    );
    assert_eq!(
        value(&world, "settings.brout.editor.header.x-api-key"),
        "",
        "a secret sent and refused is not kept either"
    );
    assert!(!anywhere(&world, HEADER));
    rest(&mut world);
}

#[test]
fn a_secret_typed_and_never_saved_is_gone_once_the_page_is_left() {
    let (daemon, _) = accepting(Some(two_providers()));
    let mut world = World::start(daemon);
    on_decision(&mut world);
    click(&mut world, "settings.brout.provider.typesafe.edit");
    typed(&mut world, "settings.brout.editor.api-key", KEY);

    click(&mut world, "settings.nav.models");
    click(&mut world, NAV);

    assert!(!shows(&world, "settings.brout.editor.api-key"));
    assert!(applies(&world).is_empty());
    assert!(named(&world, "settings.brout.secrets").ends_with("In the keychain on this machine"));
    assert!(named(&world, "settings.brout.state").ends_with(SERVING));
    rest(&mut world);
}
