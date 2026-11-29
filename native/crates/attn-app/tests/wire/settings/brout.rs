use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use attn_protocol::{InitialStateMessage, Profile, SettingsUpdatedMessage};
use attn_testkit::{Daemon, Request, Target, World, message};
use rune::Key;
use serde_json::Value;

use super::{click, field, named, open, press, rest, writes};

const KEY: &str = "brout.typesafe_key";
const GOOD: &str = "ts-live-4f7a9c2e";
const BAD: &str = "ts-typo-0000";
const REFUSED: &str = "TypeSafe refused the key: 401 Unauthorized";
const SERVING: &str = "serving 127.0.0.1:7979";

/// A home that keeps the key as the real one does: it checks the key, refusing `BAD` with
/// TypeSafe's words, stores the rest in `store`, and tells clients only where it keeps it.
fn home(settings: &[(&str, &str)], store: &'static str) -> Daemon {
    let stored: Arc<Mutex<BTreeMap<String, String>>> = Arc::new(Mutex::new(
        settings
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
    ));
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
    daemon.on("set_setting", move |r: &Request| -> Vec<Value> {
        let request_id = r["request_id"].as_str().map(str::to_owned);
        let value = r["value"].as_str().unwrap();
        let mut settings = stored.lock().unwrap();
        if value == BAD {
            return vec![message(SettingsUpdatedMessage {
                request_id,
                changed_key: Some(KEY.into()),
                success: Some(false),
                error: Some(REFUSED.into()),
                settings: Some(settings.clone()),
                ..SettingsUpdatedMessage::new()
            })];
        }
        if value.is_empty() {
            settings.remove(KEY);
            settings.insert(
                "brout.state".into(),
                "off: brout.typesafe_key is empty".into(),
            );
        } else {
            settings.insert(KEY.into(), store.into());
            settings.insert("brout.state".into(), SERVING.into());
        }
        vec![
            message(SettingsUpdatedMessage {
                request_id,
                changed_key: Some(KEY.into()),
                success: Some(true),
                ..SettingsUpdatedMessage::new()
            }),
            message(SettingsUpdatedMessage {
                settings: Some(settings.clone()),
                ..SettingsUpdatedMessage::new()
            }),
        ]
    });
    daemon
}

fn on_experimental(world: &mut World) {
    open(world);
    click(world, "settings.nav.experimental");
}

fn type_key(world: &mut World, key: &str) {
    click(world, &field(KEY));
    world.gesture(|app| app.type_text(key));
}

fn stored(world: &World) -> String {
    named(world, "settings.brout.stored").expect("the row says where the key is")
}

fn shows(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

/// Whether any element on screen names or holds `secret`.
fn anywhere(world: &World, secret: &str) -> bool {
    world
        .screen()
        .descendants(Target::key("settings.body"))
        .iter()
        .any(|n| {
            [&n.name, &n.value, &n.description]
                .into_iter()
                .flatten()
                .any(|s| s.contains(secret))
        })
}

/// Whether the key's field holds nothing, so the app no longer has what was typed: Save, which
/// needs something typed, is disabled.
fn holds_nothing(world: &World) -> bool {
    world
        .screen()
        .get(Target::key("settings.brout.save"))
        .is("disabled")
}

#[test]
fn saving_a_key_sends_it_once_and_the_row_then_shows_where_the_home_keeps_it_but_never_the_key() {
    let daemon = home(
        &[("brout.state", "off: brout.typesafe_key is empty")],
        "set (keychain)",
    );
    let mut world = World::start(daemon);
    on_experimental(&mut world);
    assert!(stored(&world).ends_with("Not set"), "{}", stored(&world));
    assert!(!shows(&world, "settings.brout.clear"));
    assert!(
        named(&world, "settings.brout.state")
            .unwrap()
            .ends_with("off: brout.typesafe_key is empty")
    );

    type_key(&mut world, GOOD);
    assert!(writes(&world).is_empty(), "typing sends nothing");
    assert!(!holds_nothing(&world));
    click(&mut world, "settings.brout.save");

    assert_eq!(writes(&world), [(KEY.to_owned(), GOOD.to_owned())]);
    assert!(
        stored(&world).ends_with("Set, in the keychain on this machine"),
        "{}",
        stored(&world)
    );
    assert!(
        named(&world, "settings.brout.state")
            .unwrap()
            .ends_with(SERVING)
    );
    assert!(
        holds_nothing(&world),
        "the row lets go of the key once sent"
    );
    assert!(!anywhere(&world, GOOD));
    assert!(shows(&world, "settings.brout.clear"));
    assert!(!shows(&world, "settings.brout.refusal"));
    rest(&mut world);
}

#[test]
fn a_refused_key_shows_the_daemons_words_in_the_row_and_the_key_set_before_stays() {
    let daemon = home(&[(KEY, "set (keychain)")], "set (keychain)");
    let mut world = World::start(daemon);
    on_experimental(&mut world);

    type_key(&mut world, BAD);
    press(&mut world, Key::Enter);

    assert_eq!(writes(&world), [(KEY.to_owned(), BAD.to_owned())]);
    assert_eq!(
        named(&world, "settings.brout.refusal").as_deref(),
        Some(REFUSED)
    );
    assert!(world.screen().get(Target::key(field(KEY))).is("invalid"));
    assert!(stored(&world).ends_with("Set, in the keychain on this machine"));
    assert!(holds_nothing(&world), "a refused key is not kept either");
    assert!(!anywhere(&world, BAD));

    type_key(&mut world, GOOD);
    press(&mut world, Key::Enter);
    assert_eq!(
        writes(&world).last().unwrap(),
        &(KEY.to_owned(), GOOD.to_owned())
    );
    assert!(!shows(&world, "settings.brout.refusal"));
    rest(&mut world);
}

#[test]
fn a_key_in_attn_database_shows_as_set_there_and_clear_sends_an_empty_set() {
    let daemon = home(
        &[(KEY, "set (attn database)"), ("brout.state", SERVING)],
        "set (attn database)",
    );
    let mut world = World::start(daemon);
    on_experimental(&mut world);
    assert!(
        stored(&world).ends_with("Set, in attn's database on this machine"),
        "{}",
        stored(&world)
    );
    assert!(!anywhere(&world, "set (attn database)"));

    click(&mut world, "settings.brout.clear");

    assert_eq!(writes(&world), [(KEY.to_owned(), String::new())]);
    assert!(stored(&world).ends_with("Not set"));
    assert!(!shows(&world, "settings.brout.clear"));
    assert!(
        named(&world, "settings.brout.state")
            .unwrap()
            .ends_with("off: brout.typesafe_key is empty")
    );
    rest(&mut world);
}

#[test]
fn a_key_typed_and_never_saved_is_gone_once_the_page_is_left_and_nothing_is_sent() {
    let daemon = home(&[], "set (keychain)");
    let mut world = World::start(daemon);
    on_experimental(&mut world);
    type_key(&mut world, GOOD);

    click(&mut world, "settings.nav.general");
    click(&mut world, "settings.nav.experimental");

    assert!(writes(&world).is_empty());
    assert!(holds_nothing(&world));
    rest(&mut world);
}

#[test]
fn while_the_home_checks_a_key_the_row_says_so_and_enter_keeps_a_second_key_unsent() {
    let daemon = home(&[], "set (keychain)");
    daemon.on("set_setting", |_| ());
    let mut world = World::start(daemon);
    on_experimental(&mut world);
    type_key(&mut world, GOOD);
    press(&mut world, Key::Enter);
    assert!(stored(&world).ends_with("Checking the key with TypeSafe…"));

    type_key(&mut world, BAD);
    press(&mut world, Key::Enter);
    let sent = world.daemon.sent_of("set_setting");
    assert_eq!(writes(&world), [(KEY.to_owned(), GOOD.to_owned())]);

    world.daemon.reply_to(
        &sent[0],
        SettingsUpdatedMessage {
            request_id: sent[0]["request_id"].as_str().map(str::to_owned),
            changed_key: Some(KEY.into()),
            success: Some(true),
            ..SettingsUpdatedMessage::new()
        },
    );
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(BTreeMap::from([(
            KEY.to_owned(),
            "set (keychain)".to_owned(),
        )])),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    assert!(stored(&world).ends_with("Set, in the keychain on this machine"));

    click(&mut world, "settings.brout.save");
    assert_eq!(
        writes(&world).last().unwrap(),
        &(KEY.to_owned(), BAD.to_owned()),
        "the second key waited in the field"
    );
    rest(&mut world);
}
