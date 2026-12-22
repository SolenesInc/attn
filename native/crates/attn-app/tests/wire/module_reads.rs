use std::collections::BTreeMap;

use attn_protocol::{ModuleScreen, ModuleSourceEvent};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World};
use serde_json::{Value, json};

use super::queue::one_desktop;
use super::sidebar::session;

const TABLE: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local names, version, said = {}, 0, "nothing refused"
local function seen(e)
	if names[e.last] then
		return
	end
	local got = attn.run("rows", { first = e.first, last = e.last })
	for i, name in got.result do
		names[e.first + i - 1] = name
	end
	version += 1
	if e.first > 1 and said == "nothing refused" then
		local sent = attn.run("send", { text = "hi" })
		local opened = attn.run("agent.open", { id = "a1" })
		said = `send {sent.outcome}: {sent.reason}; open {opened.outcome}: {opened.reason}`
	end
end
return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, {
			ui.text(said, { key = "table.said" }),
			ui.virtualList({ key = "table.rows", count = 5000, estimatedRowHeight = 24, grow = 1, minH = 0, version = version,
				onVisibleRows = seen,
				renderRow = function(i)
					return ui.row({ h = 24 }, { ui.text(names[i] or "waiting", {}) })
				end }),
		})
	end,
}
"#;

const NO_PRESS: &str =
    "command send of module files acts: a screen runs it from the person's own press or key";

fn the_files_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "files".into(),
        title: "Files".into(),
        profile_id: "work".into(),
        version: 1,
        files: BTreeMap::from([("table.luau".to_owned(), TABLE.to_owned())]),
        screens: vec![ModuleScreen {
            name: "table".into(),
            place: "tile".into(),
            script: Some("table.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn rows_shown(world: &World) -> Vec<String> {
    (world
        .screen()
        .descendants(Target::key("table.rows"))
        .into_iter())
    .filter_map(|node| node.name)
    .filter(|name| name.starts_with("Row "))
    .collect()
}

fn says(world: &World, key: &str) -> Option<String> {
    let node = world.screen().find(Target::key(key))?;
    node.name.or(node.value)
}

#[test]
fn a_tile_reads_its_rows_as_the_person_scrolls_and_runs_nothing_that_acts_without_a_press() {
    let mut initial = one_desktop(vec![session("a1", "working")]);
    (initial.settings.get_or_insert_with(BTreeMap::new))
        .insert("modules_enabled".into(), "true".into());
    let desktop = (initial.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let named =
        json!({"module": "files", "screen": "table", "subject": {"path": "/data/cities.csv"}});
    let tile = json!({"type": "tile", "tile_id": "table-tile", "tile_kind": "module", "tile_params": named.to_string()});
    desktop.tree_json = row([pane("p0"), tile]).to_string();
    let desktop_id = desktop.id.clone();
    let mut world = World::start_sized(Daemon::scripted().state(initial), (3200.0, 1000.0));
    world.daemon.on("run_module_command", |request| {
        let answer = |success: bool, rest: Value| {
            let mut answer = json!({"event": "run_module_command_result", "request_id": request["request_id"], "success": success});
            answer.as_object_mut().unwrap().extend(rest.as_object().unwrap().clone());
            vec![answer]
        };
        if request["command"] != "rows" {
            return answer(false, json!({"error": NO_PRESS}));
        }
        let (first, last) = (request["args"]["first"].as_i64().unwrap(), request["args"]["last"].as_i64().unwrap());
        let rows: Vec<String> = (first..=last).map(|n| format!("Row {n}")).collect();
        answer(true, json!({"result": {"command": "rows", "module": "files", "outcome": "ok",
            "run_id": request["run_id"], "result": rows}}))
    });
    world.daemon.emit(the_files_module());
    world.open_desktop();
    world.settle_until("the first rows draw", |world| {
        rows_shown(world).contains(&"Row 1".to_owned())
    });
    let [x, y, w, h] = (world.screen())
        .bounds(Target::key("table.rows"))
        .expect("the rows");
    world.gesture(|app| app.runtime.wheel(x + w / 2.0, y + h / 2.0, -2400.0));
    world.settle_until("the rows it scrolled to draw", |world| {
        rows_shown(world).contains(&"Row 101".to_owned())
    });
    world.settle_until("the refusals reach the screen", |world| {
        says(world, "table.said").is_some_and(|said| said.starts_with("send refused"))
    });
    let said = says(&world, "table.said").unwrap();
    assert!(
        said.contains(NO_PRESS) && said.contains("open refused: attn.run(\"agent.open\"): attn's own commands run only from the person's own press or key"),
        "{said}"
    );
    let sent = world.daemon.sent_of("run_module_command");
    assert!(sent.len() >= 3, "{sent:?}");
    for run in &sent {
        assert_eq!(run["unprompted"], true, "{run}");
        assert_eq!(
            run["tile"],
            json!({"desktop_id": desktop_id, "tile_id": "table-tile"}),
            "{run}"
        );
    }
}
