use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use attn_protocol::{
    BroutDocument, BroutResultMessage, BroutTestResult, InitialStateMessage, Profile, ProfileID,
    SettingsUpdatedMessage,
};
use attn_testkit::{Daemon, Request, Target, World, message};
use rune::Key;
use serde_json::{Value, json};

use super::{click, nav, open, press, rest, retype, tab_to, value, write, writes};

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
        (
            "brout.endpoint_state".into(),
            if routed {
                format!(r#"{{"kind":"serving","text":"{SERVING}"}}"#)
            } else {
                r#"{"kind":"no_routing","detail":"no routing entry"}"#.into()
            },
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
    let mut settings: BTreeMap<String, String> = BTreeMap::new();
    if let Some(doc) = &doc {
        settings.extend(settings_of(doc));
    }
    let stored: Stored = Arc::new(Mutex::new(settings));
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            ..Profile::default()
        }]),
        settings: Some(stored.lock().unwrap().clone()),
        ..InitialStateMessage::new()
    });
    let kept_settings = stored.clone();
    let kept_set = stored.clone();
    daemon.on("set_setting", move |r| {
        write(&kept_set, &|_: &str, _: &str| None, r)
    });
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
fn test_all_answers_on_each_row_and_moving_an_entry_applies_the_new_order_and_tests_each_again() {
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
        [
            "typesafe/jev-latest",
            "gateway/gpt-6-luna",
            "gateway/gpt-6-luna",
            "typesafe/jev-latest"
        ]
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

#[test]
fn keyboard_tab_and_search_reach_every_decision_control() {
    let (daemon, _) = accepting(Some(two_providers()));
    let mut world = World::start(daemon);
    open(&mut world);

    for query in [
        "decision",
        "attention supervisor",
        "routing",
        "providers",
        "brout",
    ] {
        retype(&mut world, "settings.search.field", query);
        assert!(
            nav(&world).iter().any(|name| name.starts_with("Decision")),
            "search {query:?} finds Decision: {:?}",
            nav(&world)
        );
    }
    click(&mut world, NAV);
    assert!(
        !shows(&world, "settings.brout.decides"),
        "Decides with does not repeat the first row of Routing"
    );

    world.gesture(|app| app.runtime.set_full_keyboard_access(true));
    for key in [
        "settings.feature.attention_supervisor",
        "settings.brout.test-all",
        "settings.brout.route.0.down",
        "settings.brout.route.0.remove",
        "settings.brout.route-add",
        "settings.brout.route-add.button",
        "settings.brout.add-provider",
        "settings.brout.provider.gateway.edit",
        "settings.brout.provider.gateway.remove",
    ] {
        tab_to(&mut world, key);
    }

    tab_to(&mut world, "settings.feature.attention_supervisor");
    press(&mut world, Key::Text(" ".into()));
    assert_eq!(
        writes(&world).last(),
        Some(&("attention_supervisor".to_owned(), "false".to_owned()))
    );
    assert!(
        world
            .screen()
            .get(Target::key("settings.section.decision"))
            .is("disabled")
    );
    rest(&mut world);

    let (empty_daemon, _) = accepting(Some(json!({"routing": [], "providers": {}})));
    let mut empty = World::start(empty_daemon);
    on_decision(&mut empty);
    assert_eq!(
        named(&empty, "settings.brout.decides"),
        "Decides with Agent's Standard tier (Settings → Models)"
    );
    assert!(
        !shows(&empty, "settings.brout.state"),
        "raw off: no routing entry is omitted on an empty page"
    );
    rest(&mut empty);

    let (listen_off_daemon, listen_off_stored) = accepting(Some(json!({
        "routing": ["gateway/fast"],
        "providers": {"gateway": {"base_url": "https://gw.example"}}
    })));
    listen_off_stored
        .lock()
        .unwrap()
        .insert("brout.state".into(), "completely rewritten text".into());
    listen_off_stored.lock().unwrap().insert(
        "brout.endpoint_state".into(),
        r#"{"kind":"listen_off","detail":"rewritten"}"#.into(),
    );
    let mut listen_off = World::start(listen_off_daemon);
    listen_off
        .daemon
        .emit(broadcast(&listen_off_stored.lock().unwrap()));
    listen_off.settle();
    on_decision(&mut listen_off);
    assert!(
        named(&listen_off, "settings.brout.state").ends_with("Local API off (brout.listen is off)"),
        "{}",
        named(&listen_off, "settings.brout.state")
    );
    rest(&mut listen_off);
}
