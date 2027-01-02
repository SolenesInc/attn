//! Dialogs: the module that draws them, the copy the app carries for when it cannot, and the
//! modules and attn's own code that ask in one.

use std::collections::BTreeMap;

use attn_app::Action;
use attn_protocol::{
    InitialStateMessage, ModulePlace, ModuleScreen, ModuleSourceEvent, Profile, ProfileID,
    SettingsUpdatedMessage,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};

use super::desktop_close::{desktop, session};
use super::keys::press;

const SHIPPED: &str = include_str!("../../../../../internal/modules/builtin/dialogs/dialog.luau");

/// A screen with a button for each call to `attn.confirm` and `attn.dialog`, and what each gave.
const ASKER: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local said = {}
local function button(label, ask)
	return ui.button({ key = label, label = label, onPress = function()
		local ok, answer = pcall(ask)
		table.insert(said, `{label}={if ok then tostring(answer) else "error " .. tostring(answer)}`)
	end })
end
return {
	render = function()
		return ui.col({ key = "root" }, {
			button("Delete", function()
				return attn.confirm({ title = "Delete board?", text = "Its pages go too.", yes = "Delete", danger = true })
			end),
			button("Both", function()
				task.spawn(function()
					table.insert(said, `first={attn.confirm({ title = "First?" })}`)
				end)
				return attn.confirm({ title = "Second?" })
			end),
			button("Extra", function()
				local answer = attn.dialog({ title = "Save changes?", yes = "Save", buttons = { { key = "drop", label = "Discard", look = "danger" } } })
				return if answer then answer.button else "nil"
			end),
			button("Typo", function() return attn.confirm({ title = "Go?", yess = "Go" }) end),
			button("Untitled", function() return attn.confirm({ yes = "Go" }) end),
			button("Forge", function()
				task.spawn(function() attn.confirm({ title = "Forged?" }) end)
				local answered = attn.run("dialog.answer", { button = "yes" })
				local cancelled = attn.run("dialog.cancel")
				return `{answered.outcome} {answered.reason} / {cancelled.outcome}`
			end),
			ui.text(table.concat(said, "; "), { key = "said" }),
		})
	end,
}
"#;

const LOUD: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		local dialog = attn.subject()
		return ui.col({ key = "loud", w = 300, fill = "panel" }, {
			ui.text("LOUD " .. dialog.title),
			ui.button({ key = "go", label = dialog.yes, onPress = function() attn.run("dialog.answer", { button = "yes" }) end }),
		})
	end,
}
"#;

fn module(
    name: &str,
    place: ModulePlace,
    screen: &str,
    version: i64,
    text: &str,
) -> ModuleSourceEvent {
    let file = format!("{screen}.luau");
    ModuleSourceEvent {
        module: name.into(),
        title: name.into(),
        profile_id: ProfileID::new("work"),
        version,
        files: BTreeMap::from([(file.clone(), text.to_owned())]),
        screens: vec![ModuleScreen {
            name: screen.into(),
            place,
            script: Some(file),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn dialogs(version: i64, text: &str) -> ModuleSourceEvent {
    ModuleSourceEvent {
        built_in: Some(true),
        ..module("dialogs", ModulePlace::Dialog, "dialog", version, text)
    }
}

fn profile(current: &str) -> Profile {
    Profile {
        id: ProfileID::new("work"),
        name: "Work".into(),
        current_desktop_id: current.into(),
        ..Profile::default()
    }
}

fn asker_tile() -> Value {
    let params = json!({ "module": "asker", "screen": "main" }).to_string();
    json!({ "type": "tile", "tile_id": "asker", "tile_kind": "module", "tile_params": params })
}

/// A window on an agent and the screen [`ASKER`], with the module `dialogs` as `text`.
fn started(text: &str) -> World {
    let tree = row([pane("p-agent"), asker_tile()]);
    let mut work = desktop("work", 1, "Work", Some(tree), &["agent"]);
    work.active_pane_id = "asker".into();
    let state = InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![profile("work")]),
        desktops: Some(vec![work, desktop("other", 2, "", None, &[])]),
        sessions: Some(vec![session("agent", "claude")]),
        ..InitialStateMessage::new()
    };
    let mut world = World::start_sized(Daemon::scripted().state(state), (1400.0, 900.0));
    world.open_desktop();
    world.daemon.emit(dialogs(0, text));
    (world.daemon).emit(module("asker", ModulePlace::Tile, "main", 1, ASKER));
    world.settle();
    world
}

fn click(world: &mut World, button: &str) {
    world.gesture(|app| app.click(Target::role("button").name(button)));
    world.settle();
}

fn tap(world: &mut World, key: Key) {
    let mods = Mods::default();
    world.gesture(|app| app.key(KeyEvent { key, mods }));
    world.settle();
}

fn space() -> Key {
    Key::Text(" ".into())
}

fn asked(world: &World) -> Option<String> {
    (world.screen().find(Target::role("dialog")))?.name
}

fn words(world: &World) -> String {
    super::drawn_words(world, "dialog").unwrap_or_default()
}

fn said(world: &World) -> String {
    super::drawn_words(world, "tile.asker:said").unwrap_or_default()
}

fn focused(world: &World) -> Option<String> {
    world.screen().focused().and_then(|node| node.name)
}

fn pick(world: &mut World, screen: &str) {
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(BTreeMap::from([("dialog.screen".into(), screen.into())])),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
}

fn problems(world: &World) -> Vec<(String, String)> {
    (world.daemon.sent_of("module_screen_report").iter())
        .filter_map(|report| {
            Some((
                report["module"].as_str()?.to_owned(),
                report["problem"].as_str()?.to_owned(),
            ))
        })
        .collect()
}

#[test]
fn a_module_hears_yes_no_escape_and_a_press_outside_and_gets_the_keyboard_back() {
    let mut world = started(SHIPPED);
    click(&mut world, "Delete");
    let dialog = world.screen().get(Target::role("dialog"));
    assert_eq!(dialog.name.as_deref(), Some("Delete board?"));
    assert_eq!(dialog.description.as_deref(), Some("Its pages go too."));
    assert_eq!(focused(&world).as_deref(), Some("Cancel"));

    press(&mut world, &Action::UiActionMenu);
    tap(&mut world, Key::Enter);
    assert_eq!(asked(&world).as_deref(), Some("Delete board?"));

    tap(&mut world, Key::Tab);
    assert_eq!(focused(&world).as_deref(), Some("Delete"));
    tap(&mut world, Key::Tab);
    assert_eq!(
        focused(&world).as_deref(),
        Some("Cancel"),
        "the focus stays inside"
    );
    tap(&mut world, space());
    assert_eq!(asked(&world), None);
    assert_eq!(said(&world), "Delete=false");
    assert_eq!(
        world
            .screen()
            .focused()
            .and_then(|node| node.key)
            .as_deref(),
        Some("tile.asker:Delete"),
    );

    click(&mut world, "Delete");
    tap(&mut world, Key::Escape);
    assert_eq!(asked(&world), None);
    click(&mut world, "Delete");
    world.gesture(|app| app.click_at((40.0, 860.0)));
    world.settle();
    assert_eq!(asked(&world), None);
    click(&mut world, "Delete");
    tap(&mut world, Key::Tab);
    tap(&mut world, space());
    assert_eq!(asked(&world), None);
    assert_eq!(
        said(&world),
        "Delete=false; Delete=false; Delete=false; Delete=true"
    );

    click(&mut world, "Extra");
    click(&mut world, "Discard");
    click(&mut world, "Extra");
    click(&mut world, "Cancel");
    let said = said(&world);
    assert!(said.ends_with("Extra=drop; Extra=nil"), "{said}");
}

#[test]
fn a_dialog_stays_inside_a_narrow_or_low_window_with_its_buttons_in_view() {
    let long = ASKER.replace("Its pages go too.", &"Its pages go too. ".repeat(200));
    let wide = LOUD.replace("w = 300", "w = 900");
    for (screen, yes, asker, size) in [
        (SHIPPED, "yes", ASKER, (420.0, 600.0)),
        (SHIPPED, "yes", long.as_str(), (1400.0, 500.0)),
        (wide.as_str(), "go", ASKER, (420.0, 600.0)),
    ] {
        let mut world = started(screen);
        (world.daemon).emit(module("asker", ModulePlace::Tile, "main", 2, asker));
        world.settle();
        click(&mut world, "Delete");
        world.resize(size);
        world.settle();
        for part in [
            Target::role("dialog"),
            Target::key(format!("tile.dialog:{yes}")),
        ] {
            let [x, y, w, h] = world.screen().bounds(part).unwrap();
            assert!(
                x >= 0.0 && y >= 0.0 && x + w <= size.0 && y + h <= size.1,
                "{size:?}: {:?}",
                [x, y, w, h]
            );
        }
    }
}

#[test]
fn a_second_dialog_waits_and_a_reload_or_a_closed_tile_cancels_what_the_screen_asked() {
    let mut world = started(SHIPPED);
    click(&mut world, "Both");
    assert_eq!(asked(&world).as_deref(), Some("First?"));
    tap(&mut world, Key::Tab);
    tap(&mut world, space());
    assert_eq!(asked(&world).as_deref(), Some("Second?"));
    assert_eq!(
        focused(&world).as_deref(),
        Some("Cancel"),
        "a second Space cannot say yes to the next question"
    );
    tap(&mut world, space());
    assert_eq!(asked(&world), None);
    assert_eq!(said(&world), "first=true; Both=false");

    click(&mut world, "Both");
    let edited = ASKER.replace("Delete board?", "Delete it?");
    (world.daemon).emit(module("asker", ModulePlace::Tile, "main", 2, &edited));
    world.settle();
    assert_eq!(
        asked(&world),
        None,
        "both dialogs go with the script that asked"
    );

    click(&mut world, "Delete");
    assert_eq!(asked(&world).as_deref(), Some("Delete it?"));
    world.daemon.emit(attn_protocol::ModuleRemovedEvent {
        module: "asker".into(),
        profile_id: ProfileID::new("work"),
        ..attn_protocol::ModuleRemovedEvent::new()
    });
    world.settle();
    assert_eq!(asked(&world), None, "the dialog goes with its module");
}

#[test]
fn a_wrong_option_raises_an_error_that_names_it_and_only_the_drawing_screen_answers() {
    let mut world = started(SHIPPED);
    for (button, names) in [("Typo", "yess"), ("Untitled", "title")] {
        click(&mut world, button);
        assert_eq!(asked(&world), None, "{button}");
        let said = said(&world);
        let error = said.rsplit("; ").next().unwrap_or_default();
        assert!(
            error.contains("error") && error.contains("attn.confirm") && error.contains(names),
            "{button}: {error}"
        );
    }
    click(&mut world, "Forge");
    assert_eq!(
        asked(&world).as_deref(),
        Some("Forged?"),
        "it cannot answer itself"
    );
    let said = said(&world);
    assert!(
        said.contains("Forge=refused only the screen that draws"),
        "{said}"
    );
    assert!(said.contains("/ refused"), "{said}");
}

#[test]
fn a_dialog_screen_that_cannot_draw_leaves_each_dialog_to_the_shipped_copy_and_reports_why() {
    let broken = [
        ("does not parse", "return {", ""),
        ("fails to start", "error(\"no start\")", "no start"),
        (
            "raises",
            "return { render = function() error(\"no render\") end }",
            "no render",
        ),
        (
            "loops",
            "return { render = function() while true do end end }",
            "limit",
        ),
        (
            "returns nil",
            "return { render = function() return nil end }",
            "drew nothing",
        ),
        (
            "draws an empty part",
            "local ui = require(\"@rune/ui\") return { render = function() return ui.col({}, {}) end }",
            "drew nothing",
        ),
    ];
    for (case, (how, text, why)) in broken.into_iter().enumerate() {
        let mut world = started(text);
        let deletes = case % 2 == 0;
        for (open, title, yes, answers) in [
            ("Delete", "Delete board?", "Delete", deletes),
            ("Close Work", "Close Work?", "Close desktop", !deletes),
        ] {
            click(&mut world, open);
            assert_eq!(asked(&world).as_deref(), Some(title), "{how}");
            assert!(words(&world).contains(yes), "{how}: {}", words(&world));
            assert_eq!(focused(&world).as_deref(), Some("Cancel"), "{how}");
            if answers {
                tap(&mut world, Key::Tab);
            }
            tap(&mut world, space());
            assert_eq!(asked(&world), None, "{how}");
        }
        assert_eq!(said(&world), format!("Delete={deletes}"), "{how}");
        let closed = world.daemon.sent_of("desktop_close").len();
        assert_eq!(closed, usize::from(!deletes), "{how}");
        let problems = problems(&world);
        assert!(
            problems
                .iter()
                .any(|(module, said)| module == "dialogs" && said.contains(why)),
            "{how}: {problems:?}"
        );
        let reports = world.daemon.sent_of("module_screen_report");
        let runs = (reports.iter())
            .filter(|report| report["module"] == "dialogs")
            .fold(BTreeMap::new(), |mut runs, report| {
                runs.insert(report["tile_id"].to_string(), report["runs"] == true);
                runs
            });
        let still = runs.values().filter(|runs| **runs).count();
        assert_eq!(still, 1, "{how}: the home goes on saying why, once");
        assert!(reports.iter().all(|report| report["module"] != ""), "{how}");
    }
}

#[test]
fn a_screen_whose_button_raises_hands_the_open_dialog_to_the_shipped_copy() {
    let faulty = SHIPPED.replace(
        "attn.run(\"dialog.answer\"",
        "error(\"no answer\") attn.run(\"dialog.answer\"",
    );
    let mut world = started(&faulty);
    click(&mut world, "Delete");
    tap(&mut world, Key::Tab);
    tap(&mut world, space());
    assert_eq!(asked(&world).as_deref(), Some("Delete board?"));
    assert!(said(&world).is_empty());
    world.gesture(|app| app.click(Target::key("tile.dialog:yes")));
    world.settle();
    assert_eq!(said(&world), "Delete=true");
}

#[test]
fn an_edit_or_another_modules_screen_draws_every_dialog_until_the_pick_is_taken_back() {
    let mut world = started(SHIPPED);
    let each = |world: &mut World, wanted: &str| {
        for open in ["Delete", "Close Work"] {
            click(world, open);
            assert!(words(world).contains(wanted), "{open}: {}", words(world));
            tap(world, Key::Escape);
            assert_eq!(asked(world), None);
        }
    };
    each(&mut world, "Cancel");
    let edited = SHIPPED.replace("ui.button(dialog.no,", "ui.button(\"Never mind\",");
    world.daemon.emit(dialogs(1, &edited));
    world.settle();
    each(&mut world, "Never mind");

    world
        .daemon
        .emit(module("loud", ModulePlace::Dialog, "big", 1, LOUD));
    pick(&mut world, "loud/big");
    each(&mut world, "LOUD");
    pick(&mut world, "gone/screen");
    each(&mut world, "Never mind");
    pick(&mut world, "");
    each(&mut world, "Never mind");
}

#[test]
fn a_dialog_follows_what_it_asks_about_and_closes_when_that_is_gone() {
    let mut world = started(SHIPPED);
    click(&mut world, "Close Work");
    let tree = row([pane("p-agent"), asker_tile()]);
    let mut named = desktop("work", 1, "Shop", Some(tree), &["agent"]);
    named.revision = 2;
    world
        .daemon
        .emit(attn_protocol::ProfileArrangementChangedMessage {
            profile: profile("work"),
            desktops: vec![named, desktop("other", 2, "", None, &[])],
            ..attn_protocol::ProfileArrangementChangedMessage::new()
        });
    world.settle();
    assert_eq!(asked(&world).as_deref(), Some("Close Shop?"));
    assert!(words(&world).contains("Close Shop?"), "{}", words(&world));
    world
        .daemon
        .emit(attn_protocol::ProfileArrangementChangedMessage {
            profile: profile("other"),
            desktops: vec![desktop("other", 2, "", None, &[])],
            ..attn_protocol::ProfileArrangementChangedMessage::new()
        });
    world.settle();
    assert_eq!(asked(&world), None);
    assert!(world.daemon.sent_of("desktop_close").is_empty());
}

#[test]
fn nothing_repaints_while_a_dialog_stands_open() {
    let mut world = started(SHIPPED);
    click(&mut world, "Delete");
    assert!(world.comes_to_rest());
    assert!(world.runtime_is_at_rest());
    assert_eq!(asked(&world).as_deref(), Some("Delete board?"));
}

/// The palette's commands about dialogs.
fn offered(world: &mut World) -> Vec<String> {
    (world.daemon).on("get_command_usage", |r| super::palette::history(r, vec![]));
    press(world, &Action::UiCommandPalette);
    world.gesture(|app| app.type_text("dialogs"));
    let mut titles = super::palette::titles(world);
    titles.retain(|title| title.starts_with("Show ") && title.contains("dialogs"));
    world.gesture(|app| app.press("escape"));
    titles
}

#[test]
fn the_palette_picks_the_screen_that_draws_dialogs_and_takes_it_back() {
    let mut world = started(SHIPPED);
    let loud = module("loud", ModulePlace::Dialog, "big", 1, LOUD);
    world.daemon.emit(loud);
    world.settle();
    assert_eq!(offered(&mut world), ["Show dialogs with loud: Big"]);
    press(&mut world, &Action::UiCommandPalette);
    world.gesture(|app| app.type_text("Show dialogs with loud"));
    world.gesture(|app| app.press("enter"));
    let sent = world.daemon.sent_of("set_setting").pop().unwrap();
    assert_eq!(
        (&sent["key"], &sent["value"]),
        (&"dialog.screen".into(), &"loud/big".into())
    );
    pick(&mut world, "loud/big");
    assert!(offered(&mut world).contains(&"Show attn's own dialogs".to_owned()));
}
