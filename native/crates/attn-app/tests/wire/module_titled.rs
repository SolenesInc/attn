use std::collections::BTreeMap;

use attn_protocol::{
    Desktop, InitialStateMessage, ModuleCommandRunResult, ModulePersonCommand, ModuleScreen,
    ModuleSourceEvent, Profile, ProfileArrangementChangedMessage, ProfileID,
    RunModuleCommandResultEvent, SettingsUpdatedMessage,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Request, Target, World, message};
use rune::Chord;
use serde_json::{Value, json};

use super::palette;
use super::shortcut_editor::{
    alert, click, default_chord, keeping_in, open_editor, pending, physical,
};

const BLANK: &str = r#"
local ui = require("@rune/ui")
return { render = function() return ui.text("a table") end }
"#;

const KEYS_OF_COUNT: &str = "shortcut-editor.keys.module.tables/count";

fn tables(profile: &str, title: &str) -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "tables".into(),
        title: "Tables".into(),
        profile_id: ProfileID::new(profile),
        version: 1,
        files: BTreeMap::from([("grid.luau".to_owned(), BLANK.to_owned())]),
        screens: vec![ModuleScreen {
            name: "grid".into(),
            title: Some("Grid".into()),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("grid.luau".into()),
            ..ModuleScreen::default()
        }],
        commands: vec![ModulePersonCommand {
            name: "count".into(),
            title: title.into(),
            ..ModulePersonCommand::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

/// A desktop with a terminal and the Tables module's screen in each of `tiles`, where `active`
/// is the active pane or tile.
fn showing(tiles: &[&str], active: &str) -> InitialStateMessage {
    let mut state = super::terminal::showing(vec![super::terminal::pane("t1", "r1")], "daemon-1");
    state.settings = Some(BTreeMap::from([("modules_enabled".into(), "true".into())]));
    let desktop = (state.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let screens = tiles.iter().map(|tile| {
        json!({"type": "tile", "tile_id": tile, "tile_kind": "module",
            "tile_params": json!({"module": "tables", "screen": "grid"}).to_string()})
    });
    desktop.tree_json = row([pane("t1")].into_iter().chain(screens)).to_string();
    desktop.active_pane_id = active.into();
    state
}

fn started(daemon: Daemon) -> World {
    let mut world = World::start(daemon);
    world.daemon.emit(tables("work", "Count the rows"));
    world.open_desktop();
    world.settle();
    world
}

pub(super) fn ended(
    request: &Request,
    outcome: &str,
    reason: Option<&str>,
    result: Option<Value>,
) -> Value {
    message(RunModuleCommandResultEvent {
        request_id: request["request_id"].as_str().map(str::to_owned),
        success: true,
        result: Some(ModuleCommandRunResult {
            command: request["command"].as_str().unwrap_or_default().into(),
            module: request["module"].as_str().unwrap_or_default().into(),
            outcome: attn_protocol::ModuleCommandOutcome::from_wire(outcome),
            reason: reason.map(str::to_owned),
            result,
            run_id: request["run_id"].as_str().unwrap_or_default().into(),
        }),
        ..RunModuleCommandResultEvent::default()
    })
}

fn runs(world: &World) -> Vec<Request> {
    world.daemon.sent_of("run_module_command")
}

fn notice(world: &World) -> Option<String> {
    let node = world.screen().find(Target::key("notice.text"))?;
    node.name
}

fn press(world: &mut World, spec: &str) {
    let event = attn_testkit::key_event(&Chord::parse(spec).unwrap());
    world.gesture(|app| app.key(event));
    world.settle();
}

pub(super) fn selected(
    world: &mut World,
    profile: &str,
    settings: BTreeMap<String, String>,
    module: ModuleSourceEvent,
) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new(profile),
            name: profile.into(),
            current_desktop_id: format!("{profile}-d1"),
            revision: 1,
            ..Profile::default()
        },
        desktops: vec![Desktop {
            id: format!("{profile}-d1"),
            profile_id: ProfileID::new(profile),
            order_key: "k1".into(),
            ..Desktop::default()
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.daemon.emit(SettingsUpdatedMessage {
        profile_id: Some(ProfileID::new(profile)),
        settings: Some(settings),
        ..SettingsUpdatedMessage::new()
    });
    world.daemon.emit(module);
    world.settle();
}

#[test]
fn the_palette_runs_a_titled_command_for_the_active_tile_first_and_says_how_it_ended() {
    for (tiles, active, tile) in [
        (&["g1", "g2"][..], "g1", Some("g1")),
        (&["g1"][..], "t1", Some("g1")),
        (&["g1", "g2"][..], "t1", None),
        (&[][..], "t1", None),
    ] {
        let mut world = started(palette::daemon(showing(tiles, active), vec![]));
        world.daemon.on("run_module_command", |request| {
            if request.get("tile").is_none() {
                return ended(request, "refused", Some("open a table first"), None);
            }
            ended(request, "ok", None, Some(json!({"rows": 3})))
        });

        palette::run_command(&mut world, "Count the rows");
        world.settle();

        let sent = runs(&world);
        assert_eq!(sent.len(), 1, "{tiles:?} {active}");
        assert_eq!(sent[0]["module"], "tables");
        assert_eq!(sent[0]["command"], "count");
        assert_eq!(sent[0]["profile_id"], "work");
        assert!(sent[0].get("args").is_none(), "{:?}", sent[0]);
        let acted = sent[0].get("tile").map(|tile| tile["tile_id"].clone());
        assert_eq!(acted, tile.map(Value::from), "{tiles:?} {active}");
        let said = match tile {
            Some(_) => "Count the rows: rows 3",
            None => "Count the rows: open a table first",
        };
        assert_eq!(notice(&world).as_deref(), Some(said));
        world.advance(std::time::Duration::from_secs(10));
        assert_eq!(notice(&world), None);
        assert!(world.runtime_is_at_rest());
    }
}

#[test]
fn a_key_the_person_sets_runs_the_command_once_however_long_it_is_held() {
    let mut state = showing(&["g1"], "g1");
    let key = |key: &str| json!({"key": key, "meta": true, "alt": true});
    let of_a_removed_module = json!({"gone/export": key("y"), "gone/sync": key("u")});
    let settings = state.settings.as_mut().unwrap();
    settings.insert("module.keys".into(), of_a_removed_module.to_string());
    let mut world = started(keeping_in(state));
    world
        .daemon
        .on("run_module_command", |r| ended(r, "ok", None, None));
    open_editor(&mut world);
    click(&mut world, KEYS_OF_COUNT);
    let of_attn = default_chord(&attn_app::Action::SessionNew);
    physical(&mut world, &of_attn.to_string());
    assert_eq!(pending(&world), None, "attn's own key is every profile's");
    assert!(alert(&world).is_some_and(|why| why.contains("in every profile")));
    assert!(world.daemon.sent_of("set_setting").is_empty());
    physical(&mut world, "mod+alt+y");
    assert_eq!(pending(&world), None);
    click(&mut world, "shortcut-editor.done");
    let write = (world.daemon.sent_of("set_setting").into_iter())
        .find(|write| write["key"] == "module.keys")
        .expect("the key is kept");
    assert_eq!(write["profile_id"], "work");
    let kept: Value = serde_json::from_str(write["value"].as_str().unwrap()).unwrap();
    assert!(kept.get("tables/count").is_some(), "{kept}");
    assert!(kept.get("gone/export").is_none(), "its key is taken");
    assert_eq!(kept["gone/sync"], key("u"));

    press(&mut world, "mod+alt+y");
    assert_eq!(runs(&world).len(), 1);
    assert_eq!(runs(&world)[0]["tile"]["tile_id"], "g1");
    assert_eq!(notice(&world).as_deref(), Some("Count the rows"));

    let held = attn_testkit::key_event(&Chord::parse("mod+alt+y").unwrap());
    for _ in 0..5 {
        world.gesture(|app| app.runtime.repeat_key(held.clone()));
    }
    world.settle();
    assert_eq!(runs(&world).len(), 1, "a held key runs its command once");

    press(&mut world, "mod+alt+y");
    assert_eq!(runs(&world).len(), 2, "a second press runs it again");
}

#[test]
fn a_commands_key_wins_over_a_default_but_not_over_one_attn_requires_or_the_person_set() {
    for (held, set_by_person, wins) in [
        (attn_app::Action::BrowserOpenTile, false, true),
        (attn_app::Action::BrowserOpenTile, true, false),
        (attn_app::Action::UiOpenSettings, false, false),
    ] {
        let chord = default_chord(&held);
        let mut key = json!({"key": letter(&chord), "meta": true});
        key["alt"] = json!(chord.has(rune::ChordMod::Alt));
        key["shift"] = json!(chord.has(rune::ChordMod::Shift));
        let mut state = showing(&["g1"], "g1");
        let settings = state.settings.as_mut().unwrap();
        if set_by_person {
            let rebound = json!({"version": 1, "overrides": {held.id(): key}});
            settings.insert("keybindings_config".into(), rebound.to_string());
        }
        settings.insert(
            "module.keys".into(),
            json!({"tables/count": key}).to_string(),
        );
        let mut world = started(Daemon::scripted().state(state));
        world
            .daemon
            .on("run_module_command", |r| ended(r, "ok", None, None));
        press(&mut world, &chord.to_string());
        assert_eq!(
            runs(&world).len(),
            usize::from(wins),
            "{held:?} {set_by_person}"
        );
    }
}

fn letter(chord: &Chord) -> String {
    match chord.key() {
        rune::ChordKey::Char(c) => c.to_string(),
        other => panic!("{other:?} is no letter"),
    }
}

#[test]
fn a_command_and_its_key_stay_in_their_profile_even_with_the_palette_open() {
    let mut state = showing(&["g1"], "g1");
    let keys = |key: &str| json!({"tables/count": {"key": key, "meta": true, "alt": true}});
    let mut settings = state.settings.clone().unwrap();
    settings.insert("module.keys".into(), keys("y").to_string());
    state.settings = Some(settings.clone());
    let mut world = started(palette::daemon(state, vec![]));
    world
        .daemon
        .on("run_module_command", |r| ended(r, "ok", None, None));
    world.gesture(|app| app.key(palette::chord(attn_app::Action::UiCommandPalette)));
    world.gesture(|app| app.type_text("Count the"));
    world.settle();
    assert!(palette::titles(&world).contains(&"Count the rows".to_owned()));

    settings.insert("module.keys".into(), keys("p").to_string());
    let theirs = tables("home", "Count the pages");
    selected(&mut world, "home", settings, theirs);
    assert!(!palette::titles(&world).contains(&"Count the rows".to_owned()));
    world.gesture(|app| app.press("enter"));
    world.settle();
    assert!(
        runs(&world).iter().all(|run| run["profile_id"] == "home"),
        "{:?}",
        runs(&world)
    );

    let before = runs(&world).len();
    press(&mut world, "mod+alt+y");
    assert_eq!(runs(&world).len(), before, "the other profile's key");
    press(&mut world, "mod+alt+p");
    assert_eq!(runs(&world).len(), before + 1);
    assert_eq!(runs(&world)[before]["profile_id"], "home");
}

#[test]
fn no_command_of_a_module_is_offered_while_modules_are_off() {
    let mut state = showing(&["g1"], "g1");
    let settings = state.settings.as_mut().unwrap();
    settings.insert("modules_enabled".into(), "false".into());
    settings.insert(
        "module.keys".into(),
        json!({"tables/count": {"key": "y", "meta": true, "alt": true}}).to_string(),
    );
    let mut world = started(palette::daemon(state, vec![]));
    press(&mut world, "mod+alt+y");
    world.gesture(|app| app.key(palette::chord(attn_app::Action::UiCommandPalette)));
    world.gesture(|app| app.type_text("Count the"));
    world.settle();
    assert!(!palette::titles(&world).contains(&"Count the rows".to_owned()));
    assert!(runs(&world).is_empty());
}
