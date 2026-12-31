use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use attn_app::Action;
use attn_protocol::{
    InitialStateMessage, ModuleScreen, ModuleSourceEvent, Profile,
    ProfileArrangementChangedMessage, ProfileID,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Node, Target, World, message};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};

use super::browser::press;
use super::queue::one_desktop;
use super::sidebar::session;

const INDEX: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local said = "nothing opened"
local function open(item: string)
	return function()
		local result = attn.run("module.showScreen", { screen = "page", subject = { item = item, kind = "page" } })
		said = `open {item}: {result.outcome}` .. (if result.reason then ` ({result.reason})` else "")
	end
end
return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, {
			ui.row({ key = "index.open.a", role = "button", label = "Open a", onPress = open("a") }, { ui.text("Open a") }),
			ui.row({ key = "index.open.b", role = "button", label = "Open b", onPress = open("b") }, { ui.text("Open b") }),
			ui.text(said, { key = "index.said" }),
		})
	end,
}
"#;

const PAGE: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local saved = "nothing saved"
return {
	render = function()
		local subject = attn.subject()
		local item = if subject then subject.item else "nothing"
		return ui.col({ grow = 1, minH = 0 }, {
			ui.text(`page for {item}`, { key = `page.for.{item}` }),
			ui.field({ key = "page.draft", label = `Draft for {item}`, lines = 4, onSubmit = function(e)
				saved = `saved {e.text}`
			end }),
			ui.text(saved, { key = `page.saved.{item}` }),
			ui.text(`draft: {attn.text("page.draft")}`, { key = `page.text.{item}` }),
			ui.row({ key = `page.fill.{item}`, role = "button", label = "Fill", onPress = function()
				attn.setText("page.draft", "one\ntwo")
			end }, { ui.text("Fill") }),
		})
	end,
}
"#;

fn the_pages_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "pages".into(),
        profile_id: ProfileID::new("work"),
        version: 1,
        files: BTreeMap::from([
            ("index.luau".to_owned(), INDEX.to_owned()),
            ("page.luau".to_owned(), PAGE.to_owned()),
        ]),
        screens: vec![
            ModuleScreen {
                name: "index".into(),
                place: attn_protocol::ModulePlace::Tile,
                script: Some("index.luau".into()),
                ..ModuleScreen::default()
            },
            ModuleScreen {
                name: "page".into(),
                place: attn_protocol::ModulePlace::Tile,
                script: Some("page.luau".into()),
                ..ModuleScreen::default()
            },
        ],
        ..ModuleSourceEvent::new()
    }
}

fn with_modules(mut message: InitialStateMessage) -> InitialStateMessage {
    let settings = message.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "true".into());
    message
}

fn index_tile() -> Value {
    let named = json!({"module": "pages", "screen": "index"});
    json!({"type": "tile", "tile_id": "index-tile", "tile_kind": "module", "tile_params": named.to_string()})
}

fn says(world: &World, key: &str) -> Option<String> {
    let node = world.screen().find(Target::key(key))?;
    node.name.or(node.value)
}

fn draft(world: &World, item: &str) -> Option<Node> {
    (world
        .screen()
        .all(Target::role("multiline-text-input").name(format!("Draft for {item}")))
        .into_iter())
    .next()
}

fn draft_text(world: &World, item: &str) -> Option<String> {
    draft(world, item).map(|node| node.value.unwrap_or_default())
}

fn arrangement(desktop: &attn_protocol::Desktop, leaves: &[Value]) -> Value {
    let mut docked = desktop.clone();
    let mut parts = vec![pane("p0"), index_tile()];
    parts.extend(leaves.iter().cloned());
    docked.tree_json = row(parts).to_string();
    docked.revision += leaves.len() as i64;
    if let Some(last) = leaves.last() {
        docked.active_pane_id = last["tile_id"].as_str().unwrap_or_default().to_owned();
    }
    message(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: docked.id.clone(),
            ..Profile::default()
        },
        desktops: vec![docked],
        ..ProfileArrangementChangedMessage::new()
    })
}

#[test]
fn a_screen_opens_a_screen_for_a_subject_in_a_tile_of_its_own_and_goes_back_to_it_for_the_same_subject()
 {
    let mut initial = with_modules(one_desktop(vec![session("a1", "working")]));
    let first = (initial.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    first.tree_json = row([pane("p0"), index_tile()]).to_string();
    let desktop = first.clone();
    let mut world = World::start_sized(Daemon::scripted().state(initial), (3200.0, 1000.0));
    world.daemon.emit(the_pages_module());
    world.open_desktop();
    let leaves: Arc<Mutex<Vec<Value>>> = Arc::default();
    let docked = leaves.clone();
    let shown = desktop.clone();
    world.daemon.on("desktop_dock_tile", move |request| {
        let mut leaves = docked.lock().unwrap();
        leaves.push(json!({"type": "tile", "tile_id": request["tile_id"],
            "tile_kind": request["tile_kind"], "tile_params": request["tile_params"]}));
        arrangement(&shown, &leaves)
    });
    world.settle_until("the index screen draws", |world| {
        says(world, "index.said").as_deref() == Some("nothing opened")
    });

    world.gesture(|app| app.click(Target::key("index.open.a")));
    world.settle_until("the page opens for a in a tile", |world| {
        says(world, "page.for.a").is_some()
    });
    assert_eq!(says(&world, "index.said").as_deref(), Some("open a: ok"));
    let params: Vec<Value> = (world.daemon.sent_of("desktop_dock_tile").iter())
        .map(|request| {
            serde_json::from_str(request["tile_params"].as_str().unwrap_or("")).unwrap_or_default()
        })
        .collect();
    assert_eq!(
        params,
        [json!({"module": "pages", "screen": "page", "subject": {"item": "a", "kind": "page"}})],
        "the tile's params carry the subject"
    );

    world.gesture(|app| app.click(Target::key("page.draft")));
    world.gesture(|app| app.type_text("about a"));

    world.gesture(|app| app.click(Target::key("index.open.b")));
    world.settle_until("the page opens for b in a second tile", |world| {
        says(world, "page.for.b").is_some()
    });
    let docks = world.daemon.sent_of("desktop_dock_tile");
    assert_eq!(docks.len(), 2, "another subject docks another tile");
    assert_ne!(
        docks[0]["tile_id"], docks[1]["tile_id"],
        "each subject has its own tile"
    );
    assert!(
        says(&world, "page.for.a").is_some(),
        "the page for a still shows beside it"
    );
    assert_eq!(
        draft_text(&world, "b").as_deref(),
        Some(""),
        "b's page starts with its own draft"
    );
    assert_eq!(
        draft_text(&world, "a").as_deref(),
        Some("about a"),
        "a's draft stays a's, though both fields have one key"
    );

    world.gesture(|app| app.click(Target::key("index.open.a")));
    world.settle_until("the index hears the second open of a", |world| {
        says(world, "index.said").as_deref() == Some("open a: ok")
    });
    assert_eq!(
        world.daemon.sent_of("desktop_dock_tile").len(),
        2,
        "a subject of two keys, built again by the script, goes to its tile instead of docking another"
    );
}

fn page_beside_an_agent() -> World {
    let mut message = with_modules(one_desktop(vec![session("a1", "working")]));
    let desktop = (message.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let named = json!({"module": "pages", "screen": "page", "subject": {"item": "a"}});
    let tile = json!({"type": "tile", "tile_id": "module-tile", "tile_kind": "module",
        "tile_params": named.to_string()});
    desktop.tree_json = row([pane("p0"), tile]).to_string();
    desktop.active_pane_id = "p0".into();
    let mut world = World::start_sized(Daemon::scripted().state(message), (1600.0, 1000.0));
    world.daemon.emit(the_pages_module());
    world.settle();
    world.open_desktop();
    world.settle_until("the page draws in its tile", |world| {
        says(world, "page.for.a").is_some()
    });
    world
}

fn with(key: Key, mods: Mods) -> KeyEvent {
    KeyEvent { key, mods }
}

#[test]
fn a_long_field_takes_lines_from_return_and_runs_on_submit_on_cmd_or_ctrl_return_with_keys_only() {
    let mut world = page_beside_an_agent();
    press(&mut world, Action::TerminalFocusRight);
    world.settle_until("the field takes the keyboard as its tile does", |world| {
        draft(world, "a").is_some_and(|field| field.is("focused"))
    });

    world.gesture(|app| app.type_text("first"));
    world.gesture(|app| app.key(with(Key::Enter, Mods::default())));
    world.gesture(|app| app.type_text("second"));
    assert_eq!(
        draft_text(&world, "a").as_deref(),
        Some("first\nsecond"),
        "Return adds a line"
    );
    assert_eq!(
        says(&world, "page.saved.a").as_deref(),
        Some("nothing saved"),
        "Return does not submit"
    );
    world.settle_until("attn.text reads every line", |world| {
        says(world, "page.text.a").as_deref() == Some("draft: first\nsecond")
    });

    let cmd = Mods {
        cmd: true,
        ..Mods::default()
    };
    world.gesture(|app| app.key(with(Key::Enter, cmd)));
    world.settle_until(
        "Return held with cmd runs onSubmit with every line",
        |world| says(world, "page.saved.a").as_deref() == Some("saved first\nsecond"),
    );

    world.gesture(|app| app.key(with(Key::Enter, Mods::default())));
    world.gesture(|app| app.type_text("third"));
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    world.gesture(|app| app.key(with(Key::Enter, ctrl)));
    world.settle_until("Return held with ctrl runs onSubmit too", |world| {
        says(world, "page.saved.a").as_deref() == Some("saved first\nsecond\nthird")
    });
    assert!(
        draft(&world, "a").is_some_and(|field| field.is("focused")),
        "the field keeps the keyboard after a submit"
    );

    world.gesture(|app| app.key(with(Key::Escape, Mods::default())));
    world.settle();
    let field = draft(&world, "a").expect("the field still draws");
    assert!(
        !field.is("focused"),
        "Escape takes the keyboard out of the field"
    );
    assert_eq!(
        field.value.as_deref(),
        Some("first\nsecond\nthird"),
        "and the field keeps its text"
    );

    world.gesture(|app| app.click(Target::key("page.fill.a")));
    world.settle_until("attn.setText puts lines in the field", |world| {
        draft_text(world, "a").as_deref() == Some("one\ntwo")
            && says(world, "page.text.a").as_deref() == Some("draft: one\ntwo")
    });
}
