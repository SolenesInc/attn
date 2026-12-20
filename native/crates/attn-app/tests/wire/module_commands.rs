use std::collections::BTreeMap;

use attn_protocol::{InitialStateMessage, ModuleScreen, ModuleSourceEvent};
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
    ModuleSourceEvent {
        module: "runs".into(),
        profile_id: "work".into(),
        version: 0,
        files: BTreeMap::from([("runs.luau".to_owned(), RUNS.to_owned())]),
        screens: vec![ModuleScreen {
            name: "runs".into(),
            place: "sidebar".into(),
            script: "runs.luau".into(),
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
