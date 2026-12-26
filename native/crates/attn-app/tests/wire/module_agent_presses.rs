//! What an agent's press in a module's tile reaches: what the module drew, and never a part that
//! attn draws there and that acts for the person.

use std::collections::BTreeMap;

use attn_protocol::{
    InitialStateMessage, ModuleDataChange, ModuleDataChangedEvent, ModuleProgramSetResultEvent,
    ModuleProgramsEvent, ModuleScreen, ModuleScreenProgram, ModuleSourceEvent, TileDrag, TilePoint,
    TileRequestMessage,
};
use attn_testkit::{Target, World, message};
use serde_json::{Value, json};

use super::ask_terminals::{ASK, attaching, drawing_state, in_the_part, spawns, the_drawn_ask};
use super::asks::{click, daemon_with, has, question, sent_answers};
use super::module_screens::says;
use super::module_shots::toggle_maximize;

const BOTH: &str = r#"
local ui = require("@rune/ui")
local pressed = 0
local heard = "no key"
return {
	render = function()
		return ui.keys({ key = "both.keys", keys = { { "j", "next" } }, onKey = function(e)
			heard = e.name
		end }, { ui.col({ grow = 1, minH = 0 }, {
			ui.button({ label = "Add", onPress = function() pressed += 1 end }),
			ui.text(`{pressed} presses, {heard}`, { key = "both.said" }),
			ui.popover({ key = "both.above", anchor = "both.said", side = "top", open = pressed > 1 }, {
				ui.ask({ key = "above.ask", ask = "a-far" }),
			}),
			ui.ask({ key = "choice.ask", ask = "a-far" }),
		}) })
	end,
}
"#;

const BODY: &str = "module.choice-tile.body";
const START: &str = "tile.choice-tile.module.programs.start";

/// A window as tall as the tile that draws both, so that every part of the ask is in view.
const TALL: (f32, f32) = (1600.0, 1400.0);

/// A module's tile on the desktop of `state` that draws a button of its own over an open ask with a
/// command, under the notice of a changed program.
fn drawing_both(state: InitialStateMessage) -> World {
    drawn_by(BOTH, state)
}

/// [`drawing_both`], with `script` as the screen's.
fn drawn_by(script: &str, state: InitialStateMessage) -> World {
    let mut asked = the_drawn_ask();
    asked.parts[0] = question("q1", "one", "Ship it?", &["Yes", "No"]);
    let daemon = daemon_with(
        state,
        vec![asked],
        &[("modules_enabled", "true"), ("surfaces_enabled", "true")],
    );
    let mut world = attaching(World::start_sized(daemon, TALL));
    world.daemon.on("module_program_set", |_| {
        message(ModuleProgramSetResultEvent {
            success: true,
            ..ModuleProgramSetResultEvent::new()
        })
    });
    world.daemon.emit(ModuleSourceEvent {
        module: "helper".into(),
        title: "Choice".into(),
        profile_id: "work".into(),
        version: 1,
        files: BTreeMap::from([("both.luau".to_owned(), script.to_owned())]),
        screens: vec![ModuleScreen {
            name: "choice".into(),
            place: "tile".into(),
            script: Some("both.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    world.daemon.emit(ModuleProgramsEvent {
        module: "helper".into(),
        profile_id: "work".into(),
        programs: vec![ModuleScreenProgram {
            program: "feed".into(),
            state: "changed".into(),
        }],
        ..ModuleProgramsEvent::new()
    });
    world.settle();
    world.open_desktop();
    world
}

fn starts(world: &World) -> usize {
    world.daemon.sent_of("module_program_set").len()
}

fn choice(n: usize) -> String {
    in_the_part(&format!("asks.q.q1.choice.{n}"))
}

fn send() -> String {
    in_the_part("asks.send")
}

fn run() -> String {
    in_the_part("asks.command.0.open")
}

/// The middle of the element `target` names, from the top left of the tile's body.
fn middle(screen: &attn_testkit::Screen, target: Target) -> TilePoint {
    let [x, y, w, h] = screen.bounds(target).expect("the element shows");
    let [left, top, ..] = screen.bounds(Target::key(BODY)).unwrap();
    TilePoint {
        x: f64::from(x - left + w / 2.0),
        y: f64::from(y - top + h / 2.0),
    }
}

fn add() -> Target {
    Target::role("button").name("Add")
}

fn at(point: &TilePoint) -> TileRequestMessage {
    TileRequestMessage {
        at: Some(point.clone()),
        ..TileRequestMessage::new()
    }
}

fn hover(point: &TilePoint) -> TileRequestMessage {
    TileRequestMessage {
        hover: Some(point.clone()),
        ..TileRequestMessage::new()
    }
}

fn drag(from: &TilePoint, to: &TilePoint) -> TileRequestMessage {
    TileRequestMessage {
        drag: Some(TileDrag {
            from: from.clone(),
            to: to.clone(),
        }),
        ..TileRequestMessage::new()
    }
}

fn agent_presses(world: &mut World, id: &str, request: TileRequestMessage) -> Value {
    let answer = world.agent_asks(TileRequestMessage {
        action: "press".into(),
        request_id: id.into(),
        desktop_id: "d1".into(),
        tile_id: "choice-tile".into(),
        ..request
    });
    answer.unwrap_or_else(|| panic!("the window never answered {id}"))
}

/// Presses, hovers and drags at `point`, with `own` a point on what the module drew, and holds that
/// each is refused as the user's own.
fn assert_refused_at(world: &mut World, what: &str, point: &TilePoint, own: &TilePoint) {
    for (way, request) in [
        ("press", at(point)),
        ("hover", hover(point)),
        ("drag from", drag(point, own)),
        ("drag to", drag(own, point)),
    ] {
        let answer = agent_presses(world, &format!("{way} {what}"), request);
        assert_ne!(answer["success"], true, "{way} {what}: {answer}");
        assert!(
            (answer["error"].as_str()).is_some_and(|why| why.contains("the user's own")),
            "{way} {what}: {answer}"
        );
    }
}

fn agent_presses_keys(world: &mut World, keys: &[&str]) -> Value {
    let request = TileRequestMessage {
        keys: Some(keys.iter().map(|&key| key.to_owned()).collect()),
        ..TileRequestMessage::new()
    };
    agent_presses(world, "keys", request)["missed"].clone()
}

#[test]
fn an_agents_press_on_the_programs_notice_starts_nothing_and_a_persons_does() {
    let mut world = drawing_both(drawing_state(None));
    let start = middle(&world.screen(), Target::key(START));
    let own = middle(&world.screen(), add());

    let answer = agent_presses(&mut world, "start", at(&start));
    assert_eq!(starts(&world), 0, "{answer}");
    assert_refused_at(&mut world, "Start", &start, &own);
    assert_eq!(
        agent_presses_keys(&mut world, &["r", "Enter", "j"]),
        json!(["r", "Enter"]),
        "only the screen's own key is heard"
    );
    assert_eq!(starts(&world), 0);

    let answer = agent_presses(&mut world, "add", at(&own));
    assert_eq!(answer["success"], true, "{answer}");
    assert_eq!(says(&world, "both.said").as_deref(), Some("1 presses, j"));

    click(&mut world, START);
    assert_eq!(starts(&world), 1, "the person's click starts the programs");
}

#[test]
fn an_agents_press_in_an_ask_a_module_draws_answers_and_runs_nothing_and_a_persons_does() {
    let mut world = drawing_both(drawing_state(None));
    let screen = world.screen();
    let own = middle(&screen, add());
    let yes = middle(&screen, Target::key(choice(0)));
    let run_at = middle(&screen, Target::key(run()));
    let prompt = middle(&screen, Target::key("asks.q.q1.prompt"));

    let answer = agent_presses(&mut world, "run", at(&run_at));
    assert!(spawns(&world).is_empty(), "{answer}");
    for (what, point) in [("Yes", &yes), ("Run", &run_at), ("the prompt", &prompt)] {
        assert_refused_at(&mut world, what, point, &own);
    }

    click(&mut world, &choice(1));
    let send_at = middle(&world.screen(), Target::key(send()));
    let answer = agent_presses(&mut world, "send", at(&send_at));
    assert!(sent_answers(&world).is_empty(), "{answer}");
    assert_refused_at(&mut world, "Send", &send_at, &own);

    let field = in_the_part("asks.q.q2.text.field");
    click(&mut world, &field);
    assert_eq!(
        agent_presses_keys(&mut world, &["x", "Enter", "Space", "1"]),
        json!(["x", "Enter", "Space", "1"]),
        "the ask's field holds the keyboard, and no key of the agent's reaches it"
    );
    let written = world.screen().get(Target::key(field)).value;
    assert_eq!(written.unwrap_or_default(), "");
    assert!(sent_answers(&world).is_empty() && spawns(&world).is_empty());

    click(&mut world, &run());
    assert_eq!(spawns(&world).len(), 1, "the person's click runs it");
    click(&mut world, "asks.close");
    click(&mut world, &send());
    let sent = sent_answers(&world);
    assert_eq!(sent.len(), 1, "the person's click sends the answer");
    assert!(sent[0].to_string().contains("No"), "{}", sent[0]);
}

#[test]
fn an_agents_press_through_an_ask_a_module_opens_above_its_tile_answers_nothing() {
    let mut world = drawing_both(drawing_state(None));
    let own = middle(&world.screen(), add());
    for id in ["first", "second"] {
        let answer = agent_presses(&mut world, id, at(&own));
        assert_eq!(answer["success"], true, "{answer}");
    }
    let above = |key: &str| format!("above.ask/{ASK}.{key}");
    assert!(
        has(&world, &above("asks.command.0.open")),
        "the ask is open above"
    );

    let screen = world.screen();
    let points = ["asks.q.q1.choice.0", "asks.command.0.open", "asks.send"]
        .map(|key| middle(&screen, Target::key(above(key))));
    for (n, point) in points.iter().enumerate() {
        agent_presses(&mut world, &format!("above {n}"), at(point));
    }
    assert!(sent_answers(&world).is_empty());
    assert!(spawns(&world).is_empty());

    click(&mut world, &above("asks.command.0.open"));
    assert_eq!(spawns(&world).len(), 1, "the person's click runs it");
}

#[test]
fn an_agents_press_reaches_no_part_of_attns_in_a_tile_out_of_view_or_in_its_own_window() {
    let seen = drawing_both(drawing_state(None));
    let screen = seen.screen();
    let own = middle(&screen, add());
    let parts = [START.to_owned(), run(), choice(0)].map(|key| middle(&screen, Target::key(key)));
    let mut state = drawing_state(None);
    state.desktops.as_mut().unwrap()[0].active_pane_id = "p0".into();
    let mut unseen = drawing_both(state);
    toggle_maximize(&mut unseen);
    assert!(!has(&unseen, BODY), "the other tile covers it");
    assert_attns_parts_refused(&mut unseen, &parts, &own);

    let bounds = json!({"x": 10.0, "y": 20.0, "width": 700.0, "height": 1300.0});
    let mut popped = drawing_both(drawing_state(Some(bounds)));
    let window = popped.tile_windows()[0].key.clone();
    let screen = popped.tile_screen(&window);
    let own = middle(&screen, add());
    let parts = [START.to_owned(), run(), choice(0)].map(|key| middle(&screen, Target::key(key)));
    assert_attns_parts_refused(&mut popped, &parts, &own);
}

fn assert_attns_parts_refused(world: &mut World, parts: &[TilePoint], own: &TilePoint) {
    for (n, point) in parts.iter().enumerate() {
        assert_refused_at(world, &format!("part {n}"), point, own);
    }
    assert_eq!(starts(world), 0);
    assert!(spawns(world).is_empty());
    let answer = agent_presses(world, "add", at(own));
    assert_eq!(answer["success"], true, "{answer}");
}

#[test]
fn an_agents_press_on_the_card_of_a_failed_script_reloads_nothing() {
    let mut world = drawn_by("error(\"no board\")", drawing_state(None));
    let reload = middle(&world.screen(), Target::role("button").name("Reload"));
    let empty = TilePoint {
        x: 300.0,
        y: 1000.0,
    };
    assert_refused_at(&mut world, "Reload", &reload, &empty);
}

/// Runs the command that `e` points at with `r`, points at the next one with `n`, and says how the
/// last one ended.
const RUNS: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local commands = { COMMANDS }
local at = 1
local said = "nothing yet"

local function run()
	local it = commands[at]
	local result = attn.run(it.run, it.with)
	said = `{it.run}: {result.outcome} {result.reason or ""}`
end

return {
	render = function()
		return ui.keys({ key = "runs.keys", keys = { { "r", "run" }, { "n", "next" } }, onKey = function(e)
			if e.name == "n" then
				at += 1
			else
				run()
			end
		end }, { ui.col({ grow = 1, minH = 0 }, {
			ui.button({ key = "runs.add", label = "Add", onPress = run }),
			ui.text(said, { key = "runs.said", wrap = true }),
		}) })
	end,
}
"#;

/// Each command that changes something at the home or outside attn, with what the person's press
/// would give it.
const THE_PERSONS: &[(&str, &str)] = &[
    ("session.priority", "id = 'api', on = true"),
    ("session.close", "id = 'api'"),
    ("session.reload", "id = 'api'"),
    ("session.settle", "id = 'api'"),
    ("session.snooze", "id = 'api', ['until'] = '1h'"),
    ("session.unsnooze", "id = 'api'"),
    ("session.rename", "id = 'api', name = 'Mine'"),
    ("session.wait", "id = 'api', ['until'] = '1h'"),
    ("session.cancelCountdown", "id = 'api'"),
    ("session.phoneNotifications", "id = 'api', level = 'none'"),
    ("session.follow", "on = true"),
    ("chat.model", "id = 'api', model = 'other'"),
    ("pr.approve", "id = 'pr-1'"),
    ("pr.refresh", ""),
    ("pr.newSession", "id = 'pr-1'"),
    ("pr.mute", "id = 'pr-1'"),
    ("pr.muteAuthor", "author = 'alice'"),
    ("pr.muteRepo", "repo = 'acme/web'"),
    ("seed.wakeNow", "id = 's-1'"),
    ("seed.resumeHere", "id = 's-1'"),
    ("whatsNew.dismiss", ""),
    ("crew.start", "member = 'mia'"),
    ("crew.close", "member = 'mia'"),
    ("bot.new", "name = 'Ada'"),
    ("bot.cancel", ""),
    ("bot.set", "bot = 'ada', name = 'Ida'"),
    ("bot.revert", "bot = 'ada', what = 'instructions'"),
    ("routine.new", "bot = 'ada', name = 'Daily', prompt = 'Go'"),
    ("routine.set", "routine = 1, prompt = 'Go'"),
    ("routine.remove", "routine = 1"),
    ("routine.run", "routine = 1"),
    ("routine.revert", "routine = 1"),
];

fn running(commands: &[(&str, &str)], state: InitialStateMessage) -> World {
    let listed: Vec<String> = (commands.iter())
        .map(|(run, with)| format!("{{ run = '{run}', with = {{ {with} }} }}"))
        .collect();
    drawn_by(&RUNS.replace("COMMANDS", &listed.join(", ")), state)
}

fn said(world: &World) -> String {
    super::drawn_words(world, "tile.choice-tile").unwrap_or_default()
}

/// The commands the window sent the home, without the answers to the agent's own requests.
fn sent(world: &World) -> Vec<Value> {
    let mut sent = world.daemon.sent();
    sent.retain(|message| message["cmd"] != "tile_result");
    sent
}

#[test]
fn an_agents_press_runs_none_of_the_persons_commands_and_a_persons_press_still_does() {
    let mut world = running(THE_PERSONS, drawing_state(None));
    let before = sent(&world);
    for (command, _) in THE_PERSONS {
        agent_presses_keys(&mut world, &["r"]);
        let words = said(&world);
        assert!(
            words.contains(&format!("{command}: refused An agent sent this press")),
            "{command}: {words}"
        );
        agent_presses_keys(&mut world, &["n"]);
    }
    assert_eq!(sent(&world), before, "nothing reached the home");

    let mut world = running(THE_PERSONS, drawing_state(None));
    let button = middle(&world.screen(), add());
    agent_presses(&mut world, "by point", at(&button));
    assert!(world.daemon.sent_of("set_session_priority").is_empty());
    click(&mut world, "runs.add");
    world.settle();
    assert_eq!(
        world.daemon.sent_of("set_session_priority").len(),
        1,
        "the person's press right after the agent's is theirs"
    );
}

#[test]
fn an_agents_press_still_opens_and_moves_things_in_the_window() {
    let mut world = running(
        &[
            (
                "link.open",
                "url = 'https://example.com/a', where = 'system'",
            ),
            ("ui.openSettings", ""),
        ],
        drawing_state(None),
    );
    agent_presses_keys(&mut world, &["r"]);
    assert_eq!(world.opened_links(), ["https://example.com/a"]);
    assert!(said(&world).contains("link.open: ok"), "{}", said(&world));
    agent_presses_keys(&mut world, &["n", "r"]);
    assert!(
        said(&world).contains("ui.openSettings: ok"),
        "{}",
        said(&world)
    );
}

/// A list whose row hears a key of its own, inside a screen that hears the same key.
const KEYS_IN_A_ROW: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local said = "nothing yet"

local agents = store.of("attn").list("sessions", {
	order = function(s) return { "all", s.id } end,
	row = function(s)
		return ui.row({ w = "full", h = 40 }, {
			ui.keys({ key = "row.keys", keys = { { "x", "Raise" } }, onKey = function()
				local result = attn.run("session.priority", { id = s.id, on = true })
				said = `row: {result.outcome} {result.reason or ""}`
			end }, { ui.text(s.id, {}) }),
		})
	end,
})

return {
	render = function()
		return ui.keys({ key = "row.outer", keys = { { "x", "Outer" }, { "f", "Focus" } }, onKey = function(e)
			if e.name == "f" then attn.focus("row.keys") else said = "outer" end
		end }, { ui.col({ grow = 1, minH = 0 }, {
			ui.text(said, { key = "row.said", wrap = true }),
			ui.list({ key = "row.list", from = agents, rowHeight = 40 }),
		}) })
	end,
}
"#;

#[test]
fn an_agents_key_in_a_lists_row_stays_the_agents_and_the_persons_next_one_is_theirs() {
    let mut world = drawn_by(KEYS_IN_A_ROW, drawing_state(None));
    let raised = |world: &World| world.daemon.sent_of("set_session_priority").len();

    world.gesture(|app| app.press("f"));
    world.settle();
    assert_eq!(agent_presses_keys(&mut world, &["x"]), json!([]));
    world.settle();
    let said = says(&world, "row.said").expect("the screen draws");
    assert!(
        said.starts_with("row: refused An agent sent this press"),
        "{said}"
    );
    assert_eq!(raised(&world), 0);

    world.gesture(|app| app.press("x"));
    world.settle();
    assert_eq!(raised(&world), 1, "{:?}", says(&world, "row.said"));
}

const ASKS_THE_HOME: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local said = "nothing yet"
return {
	render = function()
		return ui.keys({ key = "asks.keys", keys = { { "m", "Mark" } }, onKey = function()
			task.delay(5, function() attn.run("later", {}) end)
			local marked = attn.run("mark", {})
			local put = store.put("ink", "k", 1)
			local removed = store.remove("ink", "k")
			said = `{marked.outcome} {put.outcome} {removed.outcome}`
		end }, { ui.col({ grow = 1 }, { ui.text(said, { key = "asks.said" }) }) })
	end,
}
"#;

fn answering_as_the_home(world: &World) {
    world.daemon.on("run_module_command", |request| {
        vec![
            json!({"event": "run_module_command_result", "request_id": request["request_id"], "success": true,
            "result": {"command": request["command"], "module": request["module"], "outcome": "ok", "run_id": request["run_id"]}}),
        ]
    });
    world.daemon.on("change_module_data", |request| {
        vec![
            json!({"event": "change_module_data_result", "request_id": request["request_id"], "success": true,
            "result": {"module": request["module"], "path": request["path"], "changed": true}}),
        ]
    });
}

/// What the window asked the home for, each with the agent's press that it names.
fn asked_of_the_home(world: &World) -> Vec<(String, Option<String>)> {
    (world.daemon.sent().iter())
        .filter_map(|message| {
            let asked = match message["cmd"].as_str()? {
                "run_module_command" => message["command"].as_str()?,
                "change_module_data" => match message.get("value") {
                    Some(_) => "put",
                    None => "remove",
                },
                _ => return None,
            };
            let press = message.get("tile_request_id").and_then(Value::as_str);
            Some((asked.to_owned(), press.map(str::to_owned)))
        })
        .collect()
}

#[test]
fn all_that_an_agents_press_asks_of_the_home_names_it_and_what_the_persons_asks_names_none() {
    let mut world = drawn_by(ASKS_THE_HOME, drawing_state(None));
    answering_as_the_home(&world);
    let of = |press: Option<&str>| {
        ["mark", "put", "remove", "later"].map(|asked| (asked.to_owned(), press.map(str::to_owned)))
    };

    let mark = || TileRequestMessage {
        keys: Some(vec!["m".into()]),
        ..TileRequestMessage::new()
    };
    agent_presses(&mut world, "from an agent", mark());
    world.settle_until("the agent's press is answered", |world| {
        says(world, "asks.said").as_deref() == Some("ok ok ok")
    });
    world.advance(std::time::Duration::from_secs(6));
    world.settle();
    assert_eq!(asked_of_the_home(&world), of(Some("from an agent")));
    let later = world.daemon.sent_of("run_module_command").pop().unwrap();
    assert_eq!(later["unprompted"], true, "{later}");

    world.gesture(|app| app.press("m"));
    world.settle();
    world.advance(std::time::Duration::from_secs(6));
    world.settle();
    assert_eq!(asked_of_the_home(&world)[4..], of(None));
}

/// The module's program writes a new version of the screen, a surface with `nodes`.
fn draw_a_surface(world: &mut World, nodes: Value) {
    world.daemon.emit(ModuleSourceEvent {
        module: "helper".into(),
        title: "Choice".into(),
        profile_id: "work".into(),
        version: 2,
        screens: vec![ModuleScreen {
            name: "choice".into(),
            place: "tile".into(),
            surface: Some("board".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    world.daemon.emit(ModuleDataChangedEvent {
        module: "helper".into(),
        profile_id: "work".into(),
        changes: vec![ModuleDataChange {
            path: vec!["board".into()],
            value: Some(json!({ "nodes": nodes })),
        }],
        ..ModuleDataChangedEvent::new()
    });
}

#[test]
fn an_agents_press_on_a_surface_that_a_module_owns_names_it_to_the_home() {
    let mut world = drawing_both(drawing_state(None));
    answering_as_the_home(&world);
    draw_a_surface(
        &mut world,
        json!({"add": {"k": "button", "parent": "", "at": "a0",
        "p": {"label": "Add", "actions": {"press": "mark"}}}}),
    );
    world.settle_until("the surface draws", |world| {
        world.screen().find(add()).is_some() && !has(world, "both.said")
    });
    let button = middle(&world.screen(), add());
    let answer = agent_presses(&mut world, "from an agent", at(&button));
    assert_eq!(answer["success"], true, "{answer}");
    world.settle();
    world.gesture(|app| app.click(add()));
    world.settle();
    assert_eq!(
        asked_of_the_home(&world),
        [
            ("mark".to_owned(), Some("from an agent".to_owned())),
            ("mark".to_owned(), None)
        ]
    );
}

const TAKES_THE_KEYBOARD: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		return ui.keys({ key = "takes.keys", keys = { { "f", "Write" } }, onKey = function() attn.focus("takes.note") end }, {
			ui.field({ key = "takes.note" }),
		})
	end,
}
"#;

#[test]
fn an_agents_key_that_asks_for_the_keyboard_leaves_it_in_the_persons_terminal() {
    for key in ["f", "e"] {
        let mut state = drawing_state(None);
        let desktop = &mut state.desktops.as_mut().unwrap()[0];
        desktop.active_pane_id = "p0".into();
        desktop.panes[0].runtime_id = "rt-api".into();
        let mut world = drawn_by(TAKES_THE_KEYBOARD, state);
        if key == "e" {
            draw_a_surface(
                &mut world,
                json!({
                    "steps": {"k": "steps", "parent": "", "at": "a0", "p": {}},
                    "note": {"k": "field", "parent": "steps", "at": "a0", "p": {}},
                }),
            );
            world.settle_until("the steps draw", |world| {
                has(world, "choice-tile/helper.board/note")
            });
        }
        let typed = |world: &mut World, what: &str| {
            let before = world.daemon.sent_of("pty_input").len();
            world.gesture(|app| app.type_text("x"));
            world.settle();
            let typed = world.daemon.sent_of("pty_input").len();
            assert_eq!(typed, before + 1, "{key}: {what}");
        };
        typed(&mut world, "before the agent");
        assert_eq!(agent_presses_keys(&mut world, &[key]), json!([]), "{key}");
        world.settle();
        typed(&mut world, "after the agent");
    }
}
