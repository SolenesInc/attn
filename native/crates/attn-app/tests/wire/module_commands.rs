use std::collections::BTreeMap;

use attn_protocol::{CrewMember, InitialStateMessage, ModuleScreen, ModuleSourceEvent, ProfileID};
use attn_testkit::{Daemon, Target, World};
use serde_json::{Value, json};

use super::queue::{one_desktop, queue, snoozed, turn};

const RUNS: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local said = "nothing run"
local RUNS = {
	{ "open", "agent.open", { id = "a" } },
	{ "settle", "session.settle", { id = "a" } },
	{ "snooze", "session.snooze", { id = "a", ["until"] = "1h" } },
	{ "unsnooze", "session.unsnooze", { id = "s1" } },
	{ "first", "session.priority", { id = "a", on = true } },
	{ "rename", "session.rename", { id = "a", name = "store" } },
	{ "reload", "session.reload", { id = "a" } },
	{ "countdown", "session.cancelCountdown", { id = "a" } },
	{ "desktop", "desktop.goTo", { id = "d1" } },
	{ "dashboard", "session.goToDashboard", {} },
	{ "unnamed", "session.settle", {} },
	{ "nope", "session.nope", { id = "a" } },
	{ "wake", "session.wake", { id = "s1" } },
	{ "close", "session.close", { id = "b" } },
}
return {
	render = function()
		local children = { ui.text(said, { key = "said" }) }
		for _, run in RUNS do
			table.insert(children, ui.row({ key = "run." .. run[1], h = 20, role = "button", label = run[1], onPress = function()
				local result = attn.run(run[2], run[3])
				said = run[1] .. ": " .. result.outcome .. (if result.reason then " " .. result.reason else "")
			end }, { ui.text(run[1]) }))
		end
		return ui.col({ grow = 1, minH = 0 }, children)
	end,
}
"#;

fn the_runs_module() -> ModuleSourceEvent {
    runs_of(RUNS)
}

fn runs_of(script: &str) -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "runs".into(),
        title: "Runs".into(),
        profile_id: ProfileID::new("work"),
        version: 0,
        files: BTreeMap::from([("runs.luau".to_owned(), script.to_owned())]),
        screens: vec![ModuleScreen {
            name: "runs".into(),
            place: attn_protocol::ModulePlace::Sidebar,
            script: Some("runs.luau".into()),
            surface: None,
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn with_the_runs_sidebar(mut message: InitialStateMessage) -> InitialStateMessage {
    let settings = message.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "true".into());
    settings.insert("sidebar.screen".into(), "runs/runs".into());
    message
}

fn said(world: &World) -> String {
    let node = world.screen().find(Target::key("said"));
    node.and_then(|n| n.name.or(n.value)).unwrap_or_default()
}

fn run(world: &mut World, name: &str) -> String {
    world.gesture(|app| app.click(Target::role("button").name(name)));
    let ran = format!("{name}: ");
    world.settle_until(&format!("{name} gives its outcome"), |world| {
        said(world).starts_with(&ran)
    });
    said(world)
}

fn last_sent(world: &World, cmd: &str) -> Value {
    world
        .daemon
        .sent_of(cmd)
        .last()
        .cloned()
        .unwrap_or_default()
}

#[test]
fn a_screen_runs_attns_commands_by_action_id_and_hears_the_homes_outcome() {
    let world = World::start(
        Daemon::scripted().state(with_the_runs_sidebar(queue(one_desktop(vec![
            turn("a", 30),
            turn("b", 10),
            snoozed("s1", 60),
        ])))),
    );
    world.daemon.emit(the_runs_module());
    let mut world = world;
    world.settle_until("the runs screen draws", |world| {
        said(world) == "nothing run"
    });
    for cmd in [
        "settle_turn",
        "snooze_turn",
        "wake_turn",
        "set_session_priority",
        "unregister",
        "cancel_countdown",
    ] {
        world.daemon.on(cmd, |request| {
            vec![json!({"event": "command_outcome", "request_id": request["request_id"], "outcome": "ok"})]
        });
    }
    world.daemon.on("rename_session", |request| {
        vec![
            json!({"event": "command_outcome", "request_id": request["request_id"],
            "outcome": "refused", "reason": "store is taken"}),
        ]
    });
    world.daemon.on("reload_session", |request| {
        vec![
            json!({"event": "reload_session_result", "id": request["id"], "success": true}),
            json!({"event": "command_outcome", "request_id": request["request_id"], "outcome": "ok"}),
        ]
    });

    assert_eq!(run(&mut world, "open"), "open: ok");
    let shown = last_sent(&world, "desktop_show_session");
    assert_eq!(shown["session_id"], "a", "agent.open shows the agent");

    for (name, cmd, field, want) in [
        ("settle", "settle_turn", "session_id", json!("a")),
        ("unsnooze", "wake_turn", "session_id", json!("s1")),
        ("first", "set_session_priority", "priority", json!(true)),
        ("countdown", "cancel_countdown", "session_id", json!("a")),
        ("close", "unregister", "id", json!("b")),
    ] {
        assert_eq!(run(&mut world, name), format!("{name}: ok"));
        let sent = last_sent(&world, cmd);
        assert_eq!(sent[field], want, "{name} sends {cmd}");
        assert!(
            sent["request_id"].as_str().is_some_and(|id| !id.is_empty()),
            "{name} asks the home to answer: {sent}"
        );
    }
    assert_eq!(run(&mut world, "snooze"), "snooze: ok");
    let until = last_sent(&world, "snooze_turn")["until"].clone();
    assert!(
        until.as_str().is_some_and(|u| u.contains('T')),
        "a snooze for 1h sends an instant: {until}"
    );
    assert_eq!(run(&mut world, "reload"), "reload: ok");
    assert_eq!(last_sent(&world, "reload_session")["id"], "a");

    assert_eq!(
        run(&mut world, "rename"),
        "rename: refused store is taken",
        "the home's refusal reaches the screen"
    );
    assert_eq!(run(&mut world, "desktop"), "desktop: ok");
    assert_eq!(run(&mut world, "dashboard"), "dashboard: ok");
    assert_eq!(
        run(&mut world, "unnamed"),
        "unnamed: refused attn.run(\"session.settle\") needs id, the agent's id"
    );
    assert_eq!(
        run(&mut world, "nope"),
        "nope: refused a screen cannot run session.nope"
    );
    assert_eq!(
        run(&mut world, "wake"),
        "wake: refused a screen cannot run session.wake",
        "the old name is gone"
    );
}

#[test]
fn a_screen_runs_the_commands_of_attns_row_menus_on_an_agent_and_on_a_crew_member() {
    let mut state = with_the_runs_sidebar(queue(one_desktop(vec![turn("a", 30)])));
    state.crew = Some(vec![CrewMember {
        id: "scout".into(),
        name: "Scout".into(),
        profile_id: ProfileID::new("work"),
        ..CrewMember::default()
    }]);
    let world = World::start(Daemon::scripted().state(state));
    world.daemon.emit(runs_of(&RUNS.replace(
        "local RUNS = {",
        r#"local RUNS = {
	{ "crewstart", "crew.start", { member = "scout" } },
	{ "crewclose", "crew.close", { member = "scout" } },
	{ "crewdetails", "crew.details", { member = "scout" } },
	{ "stranger", "crew.start", { member = "nobody" } },
	{ "wait", "session.wait", { id = "a", ["until"] = "tomorrow" } },
	{ "mute", "session.phoneNotifications", { id = "a", level = "none", ["until"] = "1h" } },
	{ "unmute", "session.phoneNotifications", { id = "a", level = "default" } },
	{ "loud", "session.phoneNotifications", { id = "a", level = "loud" } },
	{ "move", "desktop.moveTo", { id = "a" } },
	{ "manage", "crew.manage", {} },"#,
    )));
    let mut world = world;
    world.settle_until("the runs screen draws", |world| {
        said(world) == "nothing run"
    });
    world.daemon.on("crew_start", |request| {
        vec![
            json!({"event": "crew_start_result", "request_id": request["request_id"],
            "success": true, "session_id": "a"}),
        ]
    });
    world.daemon.on("crew_close", |request| {
        vec![
            json!({"event": "crew_close_result", "request_id": request["request_id"],
            "success": false, "error": "Scout is not running"}),
        ]
    });
    world.daemon.on("wait_session", |request| {
        vec![json!({"event": "command_outcome", "request_id": request["request_id"], "outcome": "ok"})]
    });
    for (cmd, event) in [
        ("session_push_bell_set", "session_push_bell_set_result"),
        ("session_push_bell_clear", "session_push_bell_clear_result"),
    ] {
        world.daemon.on(cmd, move |request| {
            vec![json!({"event": event, "request_id": request["request_id"], "success": true})]
        });
    }

    assert_eq!(run(&mut world, "crewstart"), "crewstart: ok");
    assert_eq!(last_sent(&world, "crew_start")["member"], "member:scout");
    assert_eq!(
        last_sent(&world, "desktop_show_session")["session_id"],
        "a",
        "a started member's agent is shown, as attn's crew pill shows it"
    );
    assert_eq!(
        run(&mut world, "crewclose"),
        "crewclose: refused Scout is not running",
        "the home's refusal reaches the screen"
    );
    world.gesture(|app| app.click(Target::role("button").name("crewdetails")));
    world.settle_until(
        "crew.details opens the member in attn's crew panel",
        |world| {
            world
                .screen()
                .find(Target::key("crew.roster.scout"))
                .is_some()
        },
    );
    world.gesture(|app| app.press("escape"));
    world.settle_until("the crew panel closes", |world| {
        world
            .screen()
            .find(Target::key("crew.roster.scout"))
            .is_none()
    });
    assert_eq!(said(&world), "crewdetails: ok");
    assert_eq!(
        run(&mut world, "stranger"),
        "stranger: refused No crew member nobody in this profile"
    );

    assert_eq!(run(&mut world, "wait"), "wait: ok");
    let wait = last_sent(&world, "wait_session");
    assert_eq!(wait["session_id"], "a");
    assert!(
        wait["until"].as_str().is_some_and(|u| u.contains('T')) && wait["request_id"].is_string(),
        "a wait sends an instant and asks the home to answer: {wait}"
    );
    assert_eq!(run(&mut world, "mute"), "mute: ok");
    let muted = last_sent(&world, "session_push_bell_set");
    assert_eq!(
        (muted["session_id"].clone(), muted["level"].clone()),
        (json!("a"), json!("none"))
    );
    assert!(muted["until"].is_string(), "a timed mute ends: {muted}");
    assert_eq!(run(&mut world, "unmute"), "unmute: ok");
    assert_eq!(
        last_sent(&world, "session_push_bell_clear")["session_id"],
        "a"
    );
    assert_eq!(
        run(&mut world, "loud"),
        "loud: refused level is all, attention, none or default"
    );

    world.gesture(|app| app.click(Target::role("button").name("move")));
    world.settle_until(
        "desktop.moveTo opens the palette to pick a desktop",
        |world| world.screen().find(Target::key("palette.dialog")).is_some(),
    );
    world.gesture(|app| app.press("escape"));
    world.settle_until("the palette closes", |world| {
        world.screen().find(Target::key("palette.dialog")).is_none()
    });
    assert_eq!(said(&world), "move: ok");
    world.gesture(|app| app.click(Target::role("button").name("manage")));
    world.settle_until("crew.manage opens attn's crew panel", |world| {
        world
            .screen()
            .find(Target::key("crew.roster.scout"))
            .is_some()
    });
    world.gesture(|app| app.press("escape"));
    world.settle_until("the crew panel closes", |world| {
        world
            .screen()
            .find(Target::key("crew.roster.scout"))
            .is_none()
    });
    assert_eq!(said(&world), "manage: ok");
}

const LINKS: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local said = "nothing run"
local URL = "https://example.test/glance"
local RUNS = {
	{ "tile", { url = URL, where = "tile" } },
	{ "system", { url = URL, where = "system" } },
	{ "usual", { url = URL } },
	{ "script", { url = "javascript:alert(1)" } },
	{ "retired", { url = URL, where = "default" } },
	{ "nowhere", { url = URL, where = "window" } },
}
return {
	render = function()
		local children = { ui.text(said, { key = "said" }) }
		for _, run in RUNS do
			table.insert(children, ui.row({ key = "run." .. run[1], h = 20, role = "button", label = run[1], onPress = function()
				local result = attn.run("link.open", run[2])
				said = run[1] .. ": " .. result.outcome .. (if result.reason then " " .. result.reason else "")
			end }, { ui.text(run[1]) }))
		end
		return ui.col({ grow = 1, minH = 0 }, children)
	end,
}
"#;

#[test]
fn a_screen_opens_a_web_address_in_the_browser_tile_the_default_browser_or_as_the_keys_held_say() {
    const URL: &str = "https://example.test/glance";
    let _engine = super::browser::scripted();
    let world = World::start(
        Daemon::scripted().state(with_the_runs_sidebar(queue(one_desktop(vec![turn(
            "a", 30,
        )])))),
    );
    world.daemon.emit(runs_of(LINKS));
    let mut world = world;
    world.settle_until("the links screen draws", |world| {
        said(world) == "nothing run"
    });
    let docked = |world: &World| -> Vec<Value> { world.daemon.sent_of("desktop_dock_tile") };

    assert_eq!(run(&mut world, "tile"), "tile: ok");
    let tiles = docked(&world);
    assert_eq!(tiles.len(), 1, "{tiles:?}");
    assert_eq!(tiles[0]["tile_kind"], "browser");
    assert_eq!(tiles[0]["tile_params"], URL);
    assert!(world.opened_links().is_empty());

    assert_eq!(run(&mut world, "system"), "system: ok");
    assert_eq!(world.opened_links(), [URL]);

    assert_eq!(run(&mut world, "usual"), "usual: ok");
    assert_eq!(
        world.opened_links(),
        [URL],
        "no keys held opens the default browser"
    );
    world.gesture(|app| {
        app.hold(rune::Mods {
            cmd: true,
            logo: crate::wire::mac(),
            ctrl: !crate::wire::mac(),
            shift: true,
            ..rune::Mods::default()
        })
    });
    assert_eq!(run(&mut world, "usual"), "usual: ok");
    world.gesture(|app| app.hold(rune::Mods::default()));
    assert!(
        world.opened_links().is_empty(),
        "holding command and shift opens attn's browser tile"
    );
    assert_eq!(docked(&world).len(), 2);

    assert_eq!(
        run(&mut world, "script"),
        "script: refused only http and https browser URLs are supported: javascript:alert(1)"
    );
    assert_eq!(
        run(&mut world, "retired"),
        "retired: refused where is tile or system, not default"
    );
    assert_eq!(
        run(&mut world, "nowhere"),
        "nowhere: refused where is tile or system, not window"
    );
}

#[test]
fn a_screen_passes_its_tagged_subject_through_attn_run_unchanged() {
    const FORWARD: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local said = "idle"
return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, {
			ui.text(said, { key = "said" }),
			ui.button({ key = "send", label = "Send", onPress = function()
				local got = attn.run("show", { clip = attn.subject() })
				said = "send: " .. got.outcome
			end }),
		})
	end,
}
"#;
    let subject = json!({"attn": "file", "machine": "studio-id", "path": "/srv/take.mp4"});
    let module = ModuleSourceEvent {
        module: "runs".into(),
        title: "Runs".into(),
        profile_id: ProfileID::new("work"),
        version: 1,
        files: BTreeMap::from([("tile.luau".to_owned(), FORWARD.to_owned())]),
        screens: vec![ModuleScreen {
            name: "tile".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("tile.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    };
    let mut world = super::module_screens::in_a_tile_for(module, &subject);
    world.daemon.on("run_module_command", |request| {
        vec![json!({
            "event": "run_module_command_result",
            "request_id": request["request_id"],
            "success": true,
            "result": {
                "module": "runs",
                "command": "show",
                "run_id": request["run_id"],
                "outcome": "ok",
            },
        })]
    });
    world.settle_until("the screen draws", |world| {
        super::module_screens::says(world, "said").as_deref() == Some("idle")
    });
    world.gesture(|app| app.click(Target::role("button").name("Send")));
    world.settle_until("send gives its outcome", |world| {
        super::module_screens::says(world, "said").as_deref() == Some("send: ok")
    });
    let sent = last_sent(&world, "run_module_command");
    assert_eq!(sent["args"]["clip"], subject);
}
