use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use attn_app::Action;
use attn_protocol::{
    ModuleDataChange, ModuleDataChangedEvent, ModuleScreen, ModuleSourceEvent, Profile,
    ProfileArrangementChangedMessage, ProfileID,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World, message};
use serde_json::{Value, json};

use super::module_kept_data::every_module_of;
use super::palette::chord;
use super::queue::{one_desktop, plain};
use super::sidebar::session;

const MANIFEST: &str = include_str!("../../../../../internal/modules/testdata/tasks/module.toml");
const SCREEN: &str = include_str!("../../../../../internal/modules/testdata/tasks/tasks.luau");

fn the_tasks_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "tasks".into(),
        title: "Tasks".into(),
        profile_id: ProfileID::new("work"),
        version: 1,
        files: BTreeMap::from([
            ("module.toml".to_owned(), MANIFEST.to_owned()),
            ("tasks.luau".to_owned(), SCREEN.to_owned()),
        ]),
        screens: vec![ModuleScreen {
            name: "tasks".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("tasks.luau".into()),
            surface: None,
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn changed(path: &[&str], value: Option<Value>) -> ModuleDataChangedEvent {
    ModuleDataChangedEvent {
        module: "tasks".into(),
        profile_id: ProfileID::new("work"),
        changes: vec![ModuleDataChange {
            path: path.iter().map(|part| (*part).to_owned()).collect(),
            value,
        }],
        ..ModuleDataChangedEvent::new()
    }
}

fn open_tasks(world: &World) -> Vec<String> {
    let screen = world.screen();
    if screen.find(Target::key("todo")).is_none() {
        return Vec::new();
    }
    (screen.descendants(Target::key("todo")).into_iter())
        .filter(|node| node.role == "list-item")
        .filter_map(|node| node.name)
        .collect()
}

#[test]
fn a_task_typed_into_the_field_and_one_completed_by_a_press_go_to_the_home_and_show_from_its_data()
{
    let mut initial = one_desktop(vec![session("a1", "working")]);
    (initial.settings.get_or_insert_with(BTreeMap::new))
        .insert("modules_enabled".into(), "true".into());
    let desktop = initial
        .desktops
        .as_ref()
        .and_then(|d| d.first())
        .cloned()
        .expect("one desktop");
    let mut world = World::start(super::palette::daemon(initial, vec![]));
    world.open_desktop();
    world.daemon.emit(the_tasks_module());
    world.daemon.emit(changed(
        &["todo"],
        Some(json!({"milk": {"title": "Buy milk", "added": "2026-11-01T09:00:00Z"}})),
    ));
    world.daemon.on("desktop_dock_tile", move |request| {
        let mut docked = desktop.clone();
        let leaf = json!({"type": "tile", "tile_id": request["tile_id"], "tile_kind": request["tile_kind"],
            "tile_params": request["tile_params"]});
        docked.tree_json = row([pane("p0"), leaf]).to_string();
        docked.revision += 1;
        docked.active_pane_id = request["tile_id"].as_str().unwrap_or_default().to_owned();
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
    });
    world.daemon.on("change_module_data", |request| {
        let path: Vec<String> = serde_json::from_value(request["path"].clone()).unwrap_or_default();
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        vec![
            json!({"event": "change_module_data_result", "request_id": request["request_id"], "success": true,
                "result": {"module": "tasks", "path": path, "changed": true}}),
            message(changed(&path, request.get("value").cloned())),
        ]
    });

    world.gesture(|app| app.key(chord(Action::UiCommandPalette)));
    world.gesture(|app| app.type_text("Show Tasks in a tile"));
    world.gesture(|app| app.key(plain(rune::Key::Enter)));
    world.settle_until("the Tasks tile lists the saved task", |world| {
        open_tasks(world) == ["Buy milk"]
    });

    world.gesture(|app| app.click(Target::key("new-task")));
    world.gesture(|app| app.type_text("Call Ada"));
    let field = |world: &World| {
        (world
            .screen()
            .descendants(Target::key("new-task"))
            .into_iter())
        .find(|node| node.role == "text-input")
        .expect("the field holds a text input")
    };
    assert!(
        field(&world).is("focused"),
        "a press on the field gives it the keyboard"
    );
    assert_eq!(
        field(&world).value.as_deref().unwrap_or_default(),
        "Call Ada",
        "the field shows what was typed into it"
    );
    world.gesture(|app| app.key(plain(rune::Key::Enter)));
    world.settle_until("the typed task comes back from the home", |world| {
        open_tasks(world) == ["Buy milk", "Call Ada"]
    });
    let added = world.daemon.sent_of("change_module_data");
    assert_eq!(added.len(), 1, "one submit sends one change");
    assert_eq!(
        (
            &added[0]["module"],
            &added[0]["path"][0],
            &added[0]["value"]["title"]
        ),
        (&json!("tasks"), &json!("todo"), &json!("Call Ada")),
        "the field's text is put into the module's todo"
    );
    let field = (world
        .screen()
        .descendants(Target::key("new-task"))
        .into_iter())
    .find(|node| node.role == "text-input")
    .expect("the field holds a text input");
    assert_eq!(
        field.value.as_deref().unwrap_or_default(),
        "",
        "the field empties once it submits"
    );
    assert!(
        field.is("focused"),
        "the field keeps the keyboard once it submits"
    );
    world.gesture(|app| app.type_text("Water the plants"));
    world.gesture(|app| app.key(plain(rune::Key::Enter)));
    world.settle_until("a task typed straight after comes back too", |world| {
        open_tasks(world) == ["Buy milk", "Call Ada", "Water the plants"]
    });
    let added = world.daemon.sent_of("change_module_data");
    assert_eq!(
        added[1]["path"][1].as_str().unwrap_or_default(),
        format!("{}-2", added[0]["path"][1].as_str().unwrap_or_default()),
        "a task added in the same second as another takes the next key"
    );

    world.gesture(|app| app.click(Target::role("button").name("Complete Buy milk")));
    world.settle_until("the completed task leaves the list", |world| {
        open_tasks(world) == ["Call Ada", "Water the plants"]
    });
    let completed = world.daemon.sent_of("change_module_data");
    assert_eq!(
        (
            completed.len(),
            &completed[2]["path"],
            completed[2]["value"]["at"].is_string()
        ),
        (3, &json!(["done", "milk"]), true),
        "completing puts the task's key into done, with the time"
    );
    assert_eq!(
        world
            .screen()
            .find(Target::key("open-count"))
            .and_then(|n| n.name),
        Some("2 open".to_owned())
    );
    let ada = completed[0]["path"][1]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    world.daemon.emit(changed(
        &["todo", &ada, "title"],
        Some(json!("Call Ada back")),
    ));
    world.settle_until("a change to one field of a task redraws its row", |world| {
        open_tasks(world) == ["Call Ada back", "Water the plants"]
    });

    world.advance(std::time::Duration::from_secs(1));
    world.settle();
    assert!(
        world.runtime_is_at_rest(),
        "once the new tile's arrival has shown, the Tasks screen draws nothing more"
    );
}

/// A sidebar screen whose Send runs the module's `reply` and, when the home refuses it, keeps the
/// reply and the reason in the module's saved `drafts`, all from the one press.
const INBOX: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local attn = require("@attn/attn")
local said = "nothing sent"
local drafts = store.list("drafts", {
	order = function(draft, read, key)
		return { "kept", key }
	end,
	row = function(draft, read, at)
		return ui.text(`kept {draft.text}: {draft.reason}`, {})
	end,
})
return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, {
			ui.text(said, { key = "said" }),
			ui.button({ key = "send", label = "Send", onPress = function()
				local sent = attn.run("reply", { text = "on my way" })
				if sent.outcome == "ok" then
					said = "sent"
					return
				end
				local saved = store.put("drafts", "reply", { text = "on my way", reason = sent.reason or "" })
				said = `refused, kept {saved.outcome}`
			end }),
			ui.list({ key = "drafts", from = drafts }),
		})
	end,
}
"#;

const NOT_RUNNING: &str = "program telegram of inbox, which runs command reply, is not running";

fn the_inbox_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "inbox".into(),
        title: "Inbox".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("inbox.luau".to_owned(), INBOX.to_owned())]),
        screens: vec![ModuleScreen {
            name: "inbox".into(),
            place: attn_protocol::ModulePlace::Sidebar,
            script: Some("inbox.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn drafts_shown(world: &World) -> Vec<String> {
    (world
        .screen()
        .descendants(Target::key("drafts"))
        .into_iter())
    .filter_map(|node| node.name)
    .filter(|name| name.starts_with("kept "))
    .collect()
}

fn inbox_says(world: &World, key: &str) -> Option<String> {
    let node = world.screen().find(Target::key(key))?;
    node.name.or(node.value)
}

#[test]
fn a_reply_the_home_refuses_is_kept_in_the_modules_saved_data_by_the_same_press_and_shows_after_the_home_restarts()
 {
    let mut initial = one_desktop(vec![session("a1", "working")]);
    let settings = initial.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "true".into());
    settings.insert("sidebar.screen".into(), "inbox/inbox".into());
    settings.insert("queue_mode_enabled".into(), "true".into());
    let mut world = World::start(Daemon::scripted().state(initial));
    world.daemon.emit(the_inbox_module());
    let saved = Arc::new(Mutex::new(Vec::<(Vec<String>, Value)>::new()));
    let home = saved.clone();
    world.daemon.on("run_module_command", |request| {
        vec![json!({"event": "run_module_command_result", "request_id": request["request_id"], "success": true,
            "result": {"command": "reply", "module": "inbox", "outcome": "refused", "reason": NOT_RUNNING,
                "run_id": request["run_id"]}})]
    });
    world.daemon.on("change_module_data", move |request| {
        let path: Vec<String> = serde_json::from_value(request["path"].clone()).unwrap_or_default();
        let value = request["value"].clone();
        home.lock().unwrap().push((path.clone(), value.clone()));
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        vec![
            json!({"event": "change_module_data_result", "request_id": request["request_id"], "success": true,
                "result": {"module": "inbox", "path": path, "changed": true}}),
            message(inbox_changed(&path, Some(value))),
        ]
    });
    world.settle_until("the inbox screen draws", |world| {
        inbox_says(world, "said").as_deref() == Some("nothing sent")
    });

    world.gesture(|app| app.click(Target::key("send")));
    world.settle_until("the refused reply is kept by the same press", |world| {
        inbox_says(world, "said").as_deref() == Some("refused, kept ok")
    });
    assert_eq!(world.daemon.sent_of("run_module_command").len(), 1);
    let kept = json!({"text": "on my way", "reason": NOT_RUNNING});
    assert_eq!(
        saved.lock().unwrap().clone(),
        vec![(vec!["drafts".to_owned(), "reply".to_owned()], kept.clone())],
        "the handler writes the refusal into the module's drafts"
    );
    let shown = format!("kept on my way: {NOT_RUNNING}");
    world.settle_until(
        "the screen lists the kept reply from the home's data",
        |world| drafts_shown(world) == [shown.clone()],
    );

    world.reconnect();
    world.daemon.emit(every_module_of(
        "work",
        [(the_inbox_module(), json!({"drafts": {"reply": kept}}))],
    ));
    world.settle_until(
        "the kept reply shows again from the home's saved data",
        |world| drafts_shown(world) == [shown.clone()],
    );
}

fn inbox_changed(path: &[&str], value: Option<Value>) -> ModuleDataChangedEvent {
    ModuleDataChangedEvent {
        module: "inbox".into(),
        profile_id: ProfileID::new("work"),
        changes: vec![ModuleDataChange {
            path: path.iter().map(|part| (*part).to_owned()).collect(),
            value,
        }],
        ..ModuleDataChangedEvent::new()
    }
}

#[test]
fn store_put_and_remove_handle_slash_keys_and_refusals_from_a_press() {
    const WRITER: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local said = "ready"
return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, {
			ui.text(said, { key = "said" }),
			ui.button({ key = "put-slash", label = "Put slash", onPress = function()
				local r = store.put("drafts", "org/repo", { text = "with slash" })
				said = `put:{r.outcome}`
			end }),
			ui.button({ key = "rm-slash", label = "Remove slash", onPress = function()
				local r = store.remove("drafts", "org/repo")
				said = `rm:{r.outcome}`
			end }),
			ui.button({ key = "put-locked", label = "Put locked", onPress = function()
				local r = store.put("locked", "a", 1)
				said = `locked:{r.outcome}:{r.reason or ""}`
			end }),
		})
	end,
}
"#;
    let mut initial = one_desktop(vec![session("a1", "working")]);
    let settings = initial.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "true".into());
    settings.insert("sidebar.screen".into(), "inbox/inbox".into());
    settings.insert("queue_mode_enabled".into(), "true".into());
    let mut world = World::start(Daemon::scripted().state(initial));
    world.daemon.emit(ModuleSourceEvent {
        module: "inbox".into(),
        title: "Inbox".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("inbox.luau".to_owned(), WRITER.to_owned())]),
        screens: vec![ModuleScreen {
            name: "inbox".into(),
            place: attn_protocol::ModulePlace::Sidebar,
            script: Some("inbox.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    world.daemon.on("change_module_data", |request| {
        let path: Vec<String> = serde_json::from_value(request["path"].clone()).unwrap_or_default();
        if path.first().map(String::as_str) == Some("locked") {
            return vec![json!({
                "event": "change_module_data_result",
                "request_id": request["request_id"],
                "success": false,
                "error": "inbox's data locked is a surface, which changes only through its program's surface lines"
            })];
        }
        vec![json!({
            "event": "change_module_data_result",
            "request_id": request["request_id"],
            "success": true,
            "result": {"module": "inbox", "path": path, "changed": true}
        })]
    });
    world.settle_until("the writer screen draws", |world| {
        inbox_says(world, "said").as_deref() == Some("ready")
    });

    world.gesture(|app| app.click(Target::key("put-slash")));
    world.settle_until("put with slash succeeds", |world| {
        inbox_says(world, "said").as_deref() == Some("put:ok")
    });
    world.gesture(|app| app.click(Target::key("rm-slash")));
    world.settle_until("remove with slash succeeds", |world| {
        inbox_says(world, "said").as_deref() == Some("rm:ok")
    });
    world.gesture(|app| app.click(Target::key("put-locked")));
    world.settle_until("locked data returns refused with reason", |world| {
        inbox_says(world, "said").as_deref()
            == Some("locked:refused:inbox's data locked is a surface, which changes only through its program's surface lines")
    });

    let sent = world.daemon.sent_of("change_module_data");
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[0]["path"], json!(["drafts", "org/repo"]));
    assert_eq!(sent[0]["value"], json!({"text": "with slash"}));
    assert_eq!(sent[1]["path"], json!(["drafts", "org/repo"]));
    assert!(sent[1].get("value").is_none());
    assert_eq!(sent[2]["path"], json!(["locked", "a"]));
}
