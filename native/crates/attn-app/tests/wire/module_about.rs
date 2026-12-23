use std::collections::BTreeMap;

use attn_protocol::go_values::{WHATS_NEW_BANNER, WHATS_NEW_RELEASE};
use attn_protocol::{ModuleScreen, ModuleSourceEvent, SettingsUpdatedMessage};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World, message};
use serde_json::json;

use super::queue::one_desktop;
use super::sidebar::session;

const ABOUT_LUAU: &str = include_str!("../../../../../internal/modules/builtin/about/attn.luau");

pub(super) fn about_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "about".into(),
        title: "attn".into(),
        profile_id: "work".into(),
        version: 0,
        files: BTreeMap::from([("attn.luau".to_owned(), ABOUT_LUAU.to_owned())]),
        screens: vec![ModuleScreen {
            name: "attn".into(),
            place: "tile".into(),
            script: Some("attn.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn open_about() -> World {
    let mut state = one_desktop(vec![session("a1", "working")]);
    let settings = state.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "true".into());
    settings.insert("surfaces_enabled".into(), "true".into());
    let desktop = &mut state.desktops.as_mut().expect("desktops")[0];
    let tile = json!({
        "type": "tile",
        "tile_id": "tile-about",
        "tile_kind": "module",
        "tile_params": json!({ "module": "about", "screen": "attn" }).to_string(),
    });
    desktop.tree_json = row([pane("p1"), tile]).to_string();
    desktop.active_pane_id = "tile-about".into();

    let mut world = World::start_sized(Daemon::scripted().state(state), (1400.0, 900.0));
    world
        .daemon
        .on_file_open(|_| Ok(include_bytes!("../../assets/icon.png").to_vec()));
    world.daemon.on("set_setting", |r| {
        let key = r["key"].as_str().unwrap_or_default().to_owned();
        let value = r["value"].as_str().unwrap_or_default().to_owned();
        let mut settings = BTreeMap::from([
            ("modules_enabled".to_owned(), "true".to_owned()),
            ("surfaces_enabled".to_owned(), "true".to_owned()),
        ]);
        settings.insert(key.clone(), value);
        vec![
            message(SettingsUpdatedMessage {
                request_id: r["request_id"].as_str().map(str::to_owned),
                changed_key: Some(key),
                success: Some(true),
                ..SettingsUpdatedMessage::new()
            }),
            message(SettingsUpdatedMessage {
                settings: Some(settings),
                ..SettingsUpdatedMessage::new()
            }),
        ]
    });
    world.open_desktop();
    world.daemon.emit(about_module());
    world.settle();
    world
}

fn press_key(world: &mut World, key: &str) {
    world.gesture(|app| app.press(key));
    world.settle();
}

#[test]
fn the_about_module_draws_attn_and_keeps_the_views_keys_and_commands() {
    let mut world = open_about();

    let words = super::drawn_words(&world, "tile.tile-about").unwrap_or_default();
    assert!(words.contains("attn"), "tile words missing attn: {words}");
    assert!(
        words.contains("attention hub"),
        "tile words missing tagline: {words}"
    );
    assert!(
        words.contains(WHATS_NEW_BANNER),
        "tile words missing What's new banner: {words}"
    );

    let logo = json!({"module_file": {"module": "about", "path": "logo.png"}});
    let reads = world.daemon.sent_of("file_open");
    assert!(
        reads.iter().any(|r| r["address"] == logo),
        "the About screen asks the home for its logo: {reads:?}"
    );

    press_key(&mut world, "t");
    assert!(
        world.screen().find(Target::key("settings.nav")).is_some(),
        "key 't' should open Settings"
    );
    press_key(&mut world, "escape");
    assert!(
        world.screen().find(Target::key("settings.nav")).is_none(),
        "Escape should close Settings"
    );

    let settings_btn = attn_tile::part_key("tile-about", "settings");
    world.gesture(|app| app.click(Target::key(&settings_btn)));
    world.settle();
    assert!(
        world.screen().find(Target::key("settings.nav")).is_some(),
        "Settings button should open Settings"
    );
    press_key(&mut world, "escape");

    press_key(&mut world, "w");
    assert!(
        world
            .screen()
            .find(Target::key("whats-new.title"))
            .is_some(),
        "key 'w' should open What's new"
    );
    press_key(&mut world, "escape");
    assert!(
        world
            .screen()
            .find(Target::key("whats-new.title"))
            .is_none(),
        "Escape should close What's new"
    );

    press_key(&mut world, "j");
    press_key(&mut world, "enter");
    assert!(
        world
            .screen()
            .find(Target::key("whats-new.title"))
            .is_some(),
        "Enter should open What's new"
    );
    press_key(&mut world, "escape");

    press_key(&mut world, "d");
    let set = world
        .daemon
        .sent_of("set_setting")
        .into_iter()
        .find(|r| r["key"] == "whats_new.dismissed")
        .expect("key 'd' should send set_setting for whats_new.dismissed");
    assert_eq!(set["value"], WHATS_NEW_RELEASE);

    let after = super::drawn_words(&world, "tile.tile-about").unwrap_or_default();
    assert!(
        !after.contains(WHATS_NEW_BANNER),
        "dismissed What's new banner should disappear: {after}"
    );
}

#[test]
fn an_arrow_key_that_walks_whats_new_rings_the_button_that_holds_the_keyboard() {
    let mut world = open_about();
    let ringed = |world: &World| -> Vec<String> {
        (world.runtime().elements().iter())
            .filter(|e| e.focus_visible)
            .filter_map(|e| e.key.clone())
            .collect()
    };
    let title = |world: &World| {
        world
            .screen()
            .get(Target::key("whats-new.title"))
            .name
            .clone()
    };
    press_key(&mut world, "w");
    let first = title(&world);
    assert_eq!(ringed(&world), [""; 0], "opening it rings nothing");

    press_key(&mut world, "right");
    assert_ne!(title(&world), first);
    assert_eq!(ringed(&world), ["whats-new.primary"]);

    press_key(&mut world, "left");
    assert_eq!(title(&world), first);
    assert_eq!(ringed(&world), ["whats-new.primary"]);
}
