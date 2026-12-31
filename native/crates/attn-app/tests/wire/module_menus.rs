use std::collections::BTreeMap;

use attn_protocol::{
    InitialStateMessage, ModuleCommandRunResult, ModuleScreen, ModuleSourceEvent, ProfileID,
    RunModuleCommandResultEvent, SessionRegisteredMessage,
};
use attn_testkit::{Daemon, Target, World};
use serde_json::{Value, json};

use super::queue::one_desktop;
use super::sidebar::session;

const MENUS: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local attn = require("@attn/attn")
local menu_for: { id: string, name: string }? = nil
local renaming: string? = nil
local said = "nothing picked"
local agents = store.of("attn").list("sessions", {
	order = function(s, read)
		return { "all", s.id }
	end,
	row = function(s, read, at)
		return ui.row({ key = s.id, h = 28, gap = 6, align = "center" }, {
			ui.text(s.label, { grow = 1 }),
			ui.row({ key = "menus.more." .. s.id, w = 20, h = 20, role = "button", label = "Actions for " .. s.id, onPress = function()
				menu_for = { id = s.id, name = s.label }
			end }, { ui.text("...") }),
		})
	end,
})
return {
	render = function()
		local children = { ui.text(said, { key = "menus.said" }) }
		if menu_for then
			local agent = menu_for
			table.insert(children, ui.menu({
				key = "menus.menu",
				anchor = "menus.more." .. agent.id,
				open = true,
				label = "Actions for " .. agent.id,
				title = "Agent",
				items = {
					{ key = "priority", label = "Mark priority", icon = "flag" },
					{ key = "rename", label = "Rename session", icon = "pencil" },
					{ separator = true },
					{ key = "close", label = "Close session", detail = "now" },
				},
				note = "↑ ↓ choose",
				onPick = function(e)
					menu_for = nil
					said = "picked " .. e.key
					if e.key == "rename" then
						renaming = agent.id
						attn.setText("menus.name", agent.name)
						attn.focus("menus.name")
					end
				end,
				onDismiss = function()
					menu_for = nil
					said = "dismissed"
				end,
			}))
		end
		if renaming then
			local id = renaming
			table.insert(children, ui.popover({ key = "menus.renaming", anchor = "menus.more." .. id, open = true, w = 240, onDismiss = function()
				renaming = nil
			end }, {
				ui.field({ key = "menus.name", label = "Name", onSubmit = function(e)
					local result = attn.run("session.rename", { id = id, name = e.text })
					said = "rename " .. result.outcome
					renaming = nil
				end }),
			}))
		end
		table.insert(children, ui.list({ key = "menus.agents", from = agents }))
		return ui.col({ grow = 1, minH = 0 }, children)
	end,
}
"#;

fn with_the_menus_sidebar(mut message: InitialStateMessage) -> InitialStateMessage {
    let settings = message.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "true".into());
    settings.insert("sidebar.screen".into(), "menus/menus".into());
    settings.insert("queue_mode_enabled".into(), "true".into());
    message
}

fn the_menus_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "menus".into(),
        title: "Menus".into(),
        profile_id: ProfileID::new("work"),
        version: 0,
        files: BTreeMap::from([("menus.luau".to_owned(), MENUS.to_owned())]),
        screens: vec![ModuleScreen {
            name: "menus".into(),
            place: attn_protocol::ModulePlace::Sidebar,
            script: Some("menus.luau".into()),
            surface: None,
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn said(world: &World) -> String {
    let node = world.screen().find(Target::key("menus.said"));
    node.and_then(|n| n.name.or(n.value)).unwrap_or_default()
}

fn focused(world: &World) -> Option<String> {
    world.screen().focused().and_then(|node| node.key)
}

fn part(key: &str) -> Option<String> {
    Some(attn_tile::part_key("sidebar", key))
}

fn name_field(world: &World) -> Option<attn_testkit::Node> {
    (world
        .screen()
        .descendants(Target::key("menus.name"))
        .into_iter())
    .find(|node| node.role == "text-input")
}

#[test]
fn a_screens_menu_on_a_row_takes_the_keyboard_and_its_rename_starts_from_the_agents_name() {
    let world = World::start(
        Daemon::scripted().state(with_the_menus_sidebar(one_desktop(vec![session(
            "a1", "working",
        )]))),
    );
    world.daemon.emit(the_menus_module());
    let mut world = world;
    world.settle_until("the menus screen draws", |world| {
        said(world) == "nothing picked"
    });
    world.daemon.on("rename_session", |request| {
        vec![json!({"event": "command_outcome", "request_id": request["request_id"], "outcome": "ok"})]
    });

    world.gesture(|app| app.click(Target::role("button").name("Actions for a1")));
    world.settle_until(
        "the menu opens holding the keyboard on its first item",
        |world| focused(world) == part("menus.menu.priority"),
    );
    assert!(
        world
            .screen()
            .find(Target::key("menus.menu.close"))
            .is_some(),
        "the menu draws every item"
    );
    world.gesture(|app| app.press("escape"));
    world.settle_until("Escape runs onDismiss", |world| said(world) == "dismissed");
    assert!(
        world
            .screen()
            .find(Target::key("menus.menu.priority"))
            .is_none()
    );

    world.gesture(|app| app.click(Target::role("button").name("Actions for a1")));
    world.settle_until("the menu opens again", |world| {
        focused(world) == part("menus.menu.priority")
    });
    world.gesture(|app| app.click_at((700.0, 560.0)));
    world.settle_until("a press outside the menu runs onDismiss", |world| {
        world
            .screen()
            .find(Target::key("menus.menu.priority"))
            .is_none()
    });

    world.gesture(|app| app.click(Target::role("button").name("Actions for a1")));
    world.settle_until("the menu opens once more", |world| {
        focused(world) == part("menus.menu.priority")
    });
    world.gesture(|app| app.press("down"));
    assert_eq!(
        focused(&world),
        part("menus.menu.rename"),
        "Down moves to the next item at once, as in attn's own menus"
    );
    world.gesture(|app| app.press("enter"));
    world.settle_until(
        "Return picks rename, whose field holds the agent's name and the keyboard",
        |world| {
            name_field(world).is_some_and(|field| {
                field.value.as_deref() == Some("a1") && field.states.iter().any(|s| s == "focused")
            })
        },
    );

    world.gesture(|app| app.type_text("fresh"));
    assert_eq!(
        name_field(&world).and_then(|field| field.value).as_deref(),
        Some("fresh"),
        "typing replaces the whole name, which the field held selected"
    );
    world.gesture(|app| app.press("enter"));
    world.settle_until("the rename gives the home's outcome", |world| {
        said(world) == "rename ok"
    });
    let sent = world.daemon.sent_of("rename_session");
    let sent = sent.last().expect("a rename went to the home");
    assert_eq!(
        (sent["session_id"].clone(), sent["label"].clone()),
        (json!("a1"), json!("fresh"))
    );
}

/// A field the screen echoes with `attn.text`, set at once by one button, emptied after a command
/// by another and after a command and two writes by Keep, and set while drawing once Break is pressed.
const TEXTS: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local said = "nothing"
local broken = false
return {
	render = function()
		if broken then
			attn.setText("texts.field", "from render")
		end
		return ui.col({ grow = 1, minH = 0 }, {
			ui.field({ key = "texts.field", label = "Reply" }),
			ui.text(`echo {attn.text("texts.field")}`, { key = "texts.echo" }),
			ui.text(said, { key = "texts.said" }),
			ui.button({ key = "texts.now", label = "Set now", onPress = function()
				said = `now {attn.setText("texts.field", "set now")}`
			end }),
			ui.button({ key = "texts.send", label = "Send", onPress = function()
				local result = attn.run("send", {})
				said = `sent {result.outcome} {attn.setText("texts.field", "")}`
			end }),
			ui.button({ key = "texts.keep", label = "Keep", onPress = function()
				local result = attn.run("send", {})
				store.put("sent", "outcome", result.outcome)
				local kept = store.put("sent", "text", attn.text("texts.field"))
				said = `kept {result.outcome} {kept.outcome} {attn.setText("texts.field", "")}`
			end }),
			ui.button({ key = "texts.break", label = "Break", onPress = function()
				broken = true
			end }),
		})
	end,
}
"#;

fn texts_field(world: &World) -> String {
    (world
        .screen()
        .descendants(Target::key("texts.field"))
        .into_iter())
    .find(|node| node.role == "text-input")
    .and_then(|node| node.value)
    .unwrap_or_default()
}

fn says_texts(world: &World, key: &str) -> String {
    let node = world.screen().find(Target::key(key));
    node.and_then(|n| n.name.or(n.value)).unwrap_or_default()
}

/// Answers the `n`th run of a module command the home holds, as the program would.
fn answer_run(world: &World, n: usize) {
    let run = world.daemon.sent_of("run_module_command")[n].clone();
    world.daemon.emit(RunModuleCommandResultEvent {
        request_id: run["request_id"].as_str().map(str::to_owned),
        success: true,
        result: Some(ModuleCommandRunResult {
            command: "send".into(),
            module: "texts".into(),
            outcome: attn_protocol::ModuleCommandOutcome::Ok,
            run_id: run["run_id"].as_str().unwrap_or_default().into(),
            ..ModuleCommandRunResult::default()
        }),
        ..RunModuleCommandResultEvent::default()
    });
}

#[test]
fn a_handler_sets_a_field_at_once_and_after_its_command_only_if_the_person_typed_nothing_there_since()
 {
    let mut message = with_the_menus_sidebar(one_desktop(vec![session("a1", "working")]));
    (message.settings.as_mut().expect("settings"))
        .insert("sidebar.screen".into(), "texts/texts".into());
    let mut world = World::start(Daemon::scripted().state(message));
    world.daemon.emit(ModuleSourceEvent {
        module: "texts".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("texts.luau".to_owned(), TEXTS.to_owned())]),
        screens: vec![ModuleScreen {
            name: "texts".into(),
            place: attn_protocol::ModulePlace::Sidebar,
            script: Some("texts.luau".into()),
            surface: None,
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    world.daemon.on("run_module_command", |_| Vec::new());
    world.settle_until("the texts screen draws", |world| {
        says_texts(world, "texts.said") == "nothing"
    });

    world.gesture(|app| app.click(Target::key("texts.field")));
    world.gesture(|app| app.type_text("hello"));
    world.settle_until(
        "render's attn.text follows what the person types",
        |world| says_texts(world, "texts.echo") == "echo hello",
    );

    world.gesture(|app| app.click(Target::key("texts.now")));
    world.settle_until("setText in the press's own step applies", |world| {
        texts_field(world) == "set now" && says_texts(world, "texts.said") == "now true"
    });

    world.gesture(|app| app.click(Target::key("texts.send")));
    world.settle_until("the home holds the first run", |world| {
        world.daemon.sent_of("run_module_command").len() == 1
    });
    answer_run(&world, 0);
    world.settle_until(
        "after the command, setText applies to a field the person left alone",
        |world| texts_field(world).is_empty() && says_texts(world, "texts.said") == "sent ok true",
    );

    world.gesture(|app| app.click(Target::key("texts.field")));
    world.gesture(|app| app.type_text("abc"));
    world.gesture(|app| app.click(Target::key("texts.send")));
    world.settle_until("the home holds the second run", |world| {
        world.daemon.sent_of("run_module_command").len() == 2
    });
    world.gesture(|app| app.click(Target::key("texts.field")));
    world.gesture(|app| app.type_text("d"));
    answer_run(&world, 1);
    world.settle_until(
        "the second command's outcome reaches the handler",
        |world| says_texts(world, "texts.said") == "sent ok false",
    );
    assert_eq!(
        texts_field(&world),
        "abcd",
        "after the command, setText leaves a field the person typed in since the handler started"
    );

    world.gesture(|app| app.click(Target::key("texts.break")));
    world.settle_until("setText from render is an error the home hears", |world| {
        (world.daemon.sent_of("module_screen_report").iter()).any(|r| {
            r["screen"] == "texts"
                && r["problem"].as_str().is_some_and(|p| {
                    p.contains("a screen changes a field from a handler, not while it draws")
                })
        })
    });
}

fn answer_writes(world: &World) {
    world.daemon.on("change_module_data", |request| {
        vec![json!({"event": "change_module_data_result", "request_id": request["request_id"], "success": true,
            "result": {"module": "texts", "path": request["path"], "changed": true}})]
    });
}

#[test]
fn after_a_command_and_two_writes_a_handler_still_sets_a_field_only_if_the_person_typed_nothing_there_since_the_press()
 {
    let mut message = with_the_menus_sidebar(one_desktop(vec![session("a1", "working")]));
    (message.settings.as_mut().expect("settings"))
        .insert("sidebar.screen".into(), "texts/texts".into());
    let mut world = World::start(Daemon::scripted().state(message));
    world.daemon.emit(ModuleSourceEvent {
        module: "texts".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("texts.luau".to_owned(), TEXTS.to_owned())]),
        screens: vec![ModuleScreen {
            name: "texts".into(),
            place: attn_protocol::ModulePlace::Sidebar,
            script: Some("texts.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    world.daemon.on("run_module_command", |_| Vec::new());
    answer_writes(&world);
    world.settle_until("the texts screen draws", |world| {
        says_texts(world, "texts.said") == "nothing"
    });

    world.gesture(|app| app.click(Target::key("texts.field")));
    world.gesture(|app| app.type_text("hello"));
    world.gesture(|app| app.click(Target::key("texts.keep")));
    world.settle_until("the home holds the first run", |world| {
        world.daemon.sent_of("run_module_command").len() == 1
    });
    answer_run(&world, 0);
    world.settle_until(
        "after the command and both writes, setText applies to a field the person left alone",
        |world| {
            texts_field(world).is_empty() && says_texts(world, "texts.said") == "kept ok ok true"
        },
    );
    let writes = world.daemon.sent_of("change_module_data");
    assert_eq!(
        writes
            .iter()
            .map(|w| (w["path"].clone(), w["value"].clone()))
            .collect::<Vec<_>>(),
        vec![
            (json!(["sent", "outcome"]), json!("ok")),
            (json!(["sent", "text"]), json!("hello")),
        ],
        "both writes reach the home, in order"
    );

    world.gesture(|app| app.click(Target::key("texts.field")));
    world.gesture(|app| app.type_text("abc"));
    world.gesture(|app| app.click(Target::key("texts.keep")));
    world.settle_until("the home holds the second run", |world| {
        world.daemon.sent_of("run_module_command").len() == 2
    });
    world.gesture(|app| app.click(Target::key("texts.field")));
    world.gesture(|app| app.type_text("d"));
    answer_run(&world, 1);
    world.settle_until("the second press's writes are answered", |world| {
        says_texts(world, "texts.said") == "kept ok ok false"
    });
    assert_eq!(
        texts_field(&world),
        "abcd",
        "after the writes, setText leaves a field the person typed in since the handler started"
    );
}

/// A field the screen hands the keyboard to with `attn.focus`, and a popover always open beside a
/// pill: `onFocus` and the popover's `onHover` each run the module's `send`.
const RUNS_UNPRESSED: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, {
			ui.button({ key = "u.go", label = "Go", onPress = function()
				attn.focus("u.field")
			end }),
			ui.field({ key = "u.field", label = "Reply", onFocus = function(event)
				if event.focused then
					attn.run("send", { from = "focus" })
				end
			end }),
			ui.row({ key = "u.pill", w = 60, h = 20 }, { ui.text("pill") }),
			ui.popover({ anchor = "u.pill", open = true, onHover = function(event)
				if event.entered then
					attn.run("send", { from = "peek" })
				end
			end }, { ui.col({ key = "u.peek", w = 120, h = 40 }, { ui.text("peek") }) }),
		})
	end,
}
"#;

fn sent_from(world: &World) -> Vec<Value> {
    (world.daemon.sent_of("run_module_command").iter())
        .map(|run| run["args"]["from"].clone())
        .collect()
}

#[test]
fn a_fields_onfocus_after_attn_focus_and_a_popovers_onhover_run_their_command() {
    let mut message = with_the_menus_sidebar(one_desktop(vec![session("a1", "working")]));
    (message.settings.as_mut().expect("settings"))
        .insert("sidebar.screen".into(), "unpressed/unpressed".into());
    let mut world = World::start(Daemon::scripted().state(message));
    world.daemon.emit(ModuleSourceEvent {
        module: "unpressed".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("unpressed.luau".to_owned(), RUNS_UNPRESSED.to_owned())]),
        screens: vec![ModuleScreen {
            name: "unpressed".into(),
            place: attn_protocol::ModulePlace::Sidebar,
            script: Some("unpressed.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    world.daemon.on("run_module_command", |_| Vec::new());
    world.settle_until("the screen draws its popover", |world| {
        world.screen().find(Target::key("u.peek")).is_some()
    });

    world.gesture(|app| app.click(Target::key("u.go")));
    world.settle_until("onFocus's command reaches the home", |world| {
        sent_from(world) == ["focus"]
    });

    let [x, y, w, h] = world
        .screen()
        .bounds(Target::key("u.peek"))
        .expect("the popover is on screen");
    world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
    world.settle_until("onHover's command reaches the home", |world| {
        sent_from(world) == ["focus", "peek"]
    });
    assert!(
        world.comes_to_rest(),
        "a screen that ran its commands rests"
    );
    assert_eq!(sent_from(&world), ["focus", "peek"]);
}

/// A part whose hover runs the module's `send`, over room for each agent, a line below it, and the
/// agents, which turn around while the window follows. A press on the part makes it follow.
const RUNS_ON_HOVER: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local agents = store.of("attn").list("sessions", {
	order = function(s, read)
		return { "all", if read.value("window", "following") == (s.id == "a1") then 1 else 0 }
	end,
	row = function(s)
		return ui.text(s.id)
	end,
})
return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, {
			ui.row({ key = "h.pill", w = 60, h = 20, onHover = function()
				attn.run("send", { from = "hover" })
			end, onPress = function()
				attn.run("session.follow", { on = true })
			end }, { ui.text("pill") }),
			ui.col({ key = "h.room", h = 40 * agents:count("all") }),
			ui.row({ key = "h.below", h = 20 }, { ui.text("below") }),
			ui.list({ key = "all", from = agents }),
		})
	end,
}
"#;

fn with_the_hovers_sidebar(agents: &[&str]) -> World {
    with_a_hovers_sidebar(agents, RUNS_ON_HOVER)
}

fn with_a_hovers_sidebar(agents: &[&str], source: &str) -> World {
    let agents = agents.iter().map(|id| session(id, "working")).collect();
    let mut message = with_the_menus_sidebar(one_desktop(agents));
    (message.settings.as_mut().expect("settings"))
        .insert("sidebar.screen".into(), "hovers/hovers".into());
    let mut world = World::start(Daemon::scripted().state(message));
    world.daemon.emit(ModuleSourceEvent {
        module: "hovers".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("hovers.luau".to_owned(), source.to_owned())]),
        screens: vec![ModuleScreen {
            name: "hovers".into(),
            place: attn_protocol::ModulePlace::Sidebar,
            script: Some("hovers.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    world.daemon.on("run_module_command", |_| Vec::new());
    world.settle_until("the screen draws", |world| {
        world.screen().find(Target::key("all/a1")).is_some()
    });
    world
}

/// The tops that the part keyed `key` passed through, each once in a row.
fn tops_of(rec: &rune::motion_gate::Recording, key: &str) -> Vec<f32> {
    let track = (rec.tracks.iter())
        .find(|track| track.path.ends_with(key))
        .unwrap_or_else(|| panic!("{key} is drawn"));
    let mut tops: Vec<f32> = track.frames.iter().map(|(_, at)| at.rect[1]).collect();
    tops.dedup();
    tops
}

#[test]
fn an_agent_that_starts_after_a_hover_ran_a_command_moves_the_screen_at_once() {
    let mut world = with_the_hovers_sidebar(&["a1"]);
    let [x, y, w, h] = (world.screen().bounds(Target::key("h.pill"))).expect("the pill");

    let rec = world.record(60.0, 0.5, |daemon, app| {
        app.move_to((x + w / 2.0, y + h / 2.0));
        daemon.emit(SessionRegisteredMessage {
            session: session("a2", "working"),
            ..SessionRegisteredMessage::new()
        });
    });

    assert_eq!(sent_from(&world), ["hover"]);
    let tops = tops_of(&rec, "h.below");
    assert_eq!(tops.len(), 2, "it moves once: {tops:?}");
}

#[test]
fn the_rows_that_a_press_puts_in_another_order_slide_there() {
    let mut world = with_the_hovers_sidebar(&["a1", "a2"]);

    let rec = world.record(60.0, 0.5, |_, app| app.click(Target::key("h.pill")));

    let tops = tops_of(&rec, "all%2Fa1");
    assert!(tops.len() > 2, "it jumps: {tops:?}");
}

#[test]
fn the_rows_that_a_press_moves_slide_when_an_update_has_time_to_place_only_one() {
    let one_row_an_update = RUNS_ON_HOVER.replace(
        "\t\treturn { \"all\"",
        "\t\tlocal t0 = os.clock()\n\t\twhile os.clock() - t0 < 0.006 do end\n\t\treturn { \"all\"",
    );
    let mut world = with_a_hovers_sidebar(&["a1", "a2"], &one_row_an_update);

    let rec = world.record(60.0, 0.5, |_, app| app.click(Target::key("h.pill")));

    let tops = tops_of(&rec, "all%2Fa1");
    assert!(tops.len() > 2, "it jumps: {tops:?}");
}
