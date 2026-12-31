//! An agent's press in a module's tile does what the person's does, on what the module drew and on
//! what attn draws there.

use std::collections::BTreeMap;

use attn_protocol::{
    InitialStateMessage, ModuleProgramSetResultEvent, ModuleProgramsEvent, ModuleScreen,
    ModuleScreenProgram, ModuleSourceEvent, ProfileID, TilePoint, TileRequestMessage,
};
use attn_testkit::{Target, World, message};
use serde_json::{Value, json};

use super::ask_terminals::{attaching, drawing_state, in_the_part, spawns, the_drawn_ask};
use super::asks::{click, daemon_with, has, question, sent_answers};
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
    let daemon = daemon_with(state, vec![asked], &[("modules_enabled", "true")]);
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
        profile_id: ProfileID::new("work"),
        version: 1,
        files: BTreeMap::from([("both.luau".to_owned(), script.to_owned())]),
        screens: vec![ModuleScreen {
            name: "choice".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("both.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    world.daemon.emit(ModuleProgramsEvent {
        module: "helper".into(),
        profile_id: ProfileID::new("work"),
        programs: vec![ModuleScreenProgram {
            program: "feed".into(),
            state: attn_protocol::ModuleProgramStatus::Changed,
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
    middle_in(screen, BODY, target)
}

/// The middle of the element `target` names, from the top left of the tile body keyed `body`.
pub(super) fn middle_in(screen: &attn_testkit::Screen, body: &str, target: Target) -> TilePoint {
    let [x, y, w, h] = screen.bounds(target).expect("the element shows");
    let [left, top, ..] = screen.bounds(Target::key(body)).unwrap();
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

fn agent_presses(world: &mut World, id: &str, request: TileRequestMessage) -> Value {
    let answer = world.agent_asks(TileRequestMessage {
        action: attn_protocol::TileAction::Press,
        request_id: id.into(),
        desktop_id: "d1".into(),
        tile_id: "choice-tile".into(),
        ..request
    });
    answer.unwrap_or_else(|| panic!("the window never answered {id}"))
}

fn agent_presses_keys(world: &mut World, keys: &[&str]) -> Value {
    let request = TileRequestMessage {
        keys: Some(keys.iter().map(|&key| key.to_owned()).collect()),
        ..TileRequestMessage::new()
    };
    let id = format!("keys-{}", world.daemon.sent_of("tile_result").len());
    agent_presses(world, &id, request)["missed"].clone()
}

fn agent_presses_part(world: &mut World, id: &str, target: Target) {
    let point = middle(&world.screen(), target);
    let answer = agent_presses(world, id, at(&point));
    assert_eq!(answer["success"], true, "{id}: {answer}");
    world.settle();
}

#[test]
fn an_agents_press_on_start_in_the_programs_notice_starts_the_programs() {
    let mut world = drawing_both(drawing_state(None));
    agent_presses_part(&mut world, "start", Target::key(START));
    assert_eq!(starts(&world), 1);
}

#[test]
fn an_agents_press_answers_an_ask_a_module_draws_and_runs_its_command() {
    let mut world = drawing_both(drawing_state(None));
    agent_presses_part(&mut world, "run", Target::key(run()));
    assert_eq!(spawns(&world).len(), 1);
    click(&mut world, "asks.close");

    agent_presses_part(&mut world, "no", Target::key(choice(1)));
    agent_presses_part(&mut world, "send", Target::key(send()));
    let sent = sent_answers(&world);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].to_string().contains("No"), "{}", sent[0]);
}

#[test]
fn an_agents_press_answers_an_ask_in_a_tile_out_of_view() {
    let mut seen = drawing_both(drawing_state(None));
    let picks = middle(&seen.screen(), Target::key(choice(1)));
    click(&mut seen, &choice(1));
    let sends = middle(&seen.screen(), Target::key(send()));
    let mut state = drawing_state(None);
    state.desktops.as_mut().unwrap()[0].active_pane_id = "p0".into();
    let mut unseen = drawing_both(state);
    toggle_maximize(&mut unseen);
    assert!(!has(&unseen, BODY), "the other tile covers it");
    for (id, point) in [("no", picks), ("send", sends)] {
        let answer = agent_presses(&mut unseen, id, at(&point));
        assert_eq!(answer["success"], true, "{id}: {answer}");
        unseen.settle();
    }
    assert_eq!(sent_answers(&unseen).len(), 1);
}

#[test]
fn an_agents_press_reaches_attns_parts_in_a_tiles_own_window() {
    let bounds = json!({"x": 10.0, "y": 20.0, "width": 700.0, "height": 1300.0});
    let mut world = drawing_both(drawing_state(Some(bounds)));
    let window = world.tile_windows()[0].key.clone();
    for key in [choice(1), send(), START.to_owned()] {
        let point = middle(&world.tile_screen(&window), Target::key(key.clone()));
        let answer = agent_presses(&mut world, &key, at(&point));
        assert_eq!(answer["success"], true, "{key}: {answer}");
        world.settle();
    }
    assert_eq!(starts(&world), 1);
    assert_eq!(sent_answers(&world).len(), 1);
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

/// Commands that change something at the home, in the window or outside attn, with their arguments.
const CHANGES: &[(&str, &str)] = &[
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
    (
        "skill.new",
        "bot = 'ada', title = 'Sum up', description = 'After a call'",
    ),
    ("skill.set", "bot = 'ada', skill = 'sum-up', steps = 'Go'"),
    ("skill.remove", "bot = 'ada', skill = 'sum-up'"),
    ("skill.revert", "bot = 'ada', skill = 'sum-up'"),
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

/// The commands the window sent the home, without their ids and without the answers to the agent's
/// own requests.
fn sent(world: &World) -> Vec<Value> {
    let mut sent = world.daemon.sent();
    sent.retain(|message| message["cmd"] != "tile_result");
    for message in &mut sent {
        message
            .as_object_mut()
            .expect("a command")
            .remove("request_id");
    }
    sent
}

#[test]
fn an_agents_press_runs_each_of_attns_commands_as_the_persons_does() {
    for command in CHANGES {
        let one = std::slice::from_ref(command);
        let mut agents = running(one, drawing_state(None));
        let unpressed = (said(&agents), sent(&agents));
        agent_presses_part(&mut agents, "run", add());
        let mut persons = running(one, drawing_state(None));
        click(&mut persons, "runs.add");
        persons.settle();

        assert_ne!((said(&agents), sent(&agents)), unpressed, "{command:?}");
        assert_eq!(said(&agents), said(&persons), "{command:?}");
        assert_eq!(sent(&agents), sent(&persons), "{command:?}");
    }
}

#[test]
fn an_agents_press_opens_and_moves_things_in_the_window() {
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

const ASKS_FOR_THE_KEYBOARD: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local heard = ""
local agents = store.of("attn").list("sessions", {
	order = function(s) return { "all", s.id } end,
	row = function(s)
		return ui.keys({ key = "takes.row", keys = { { "x", "Mark" } }, onKey = function() heard ..= "[row]" end }, { ui.text(s.id, {}) })
	end,
})
return {
	render = function()
		return ui.keys({ key = "takes.keys", keys = { { "f", "Write" }, { "g", "After" }, { "r", "Row" } }, onKey = function(e)
			heard ..= e.name
			if e.name == "f" then attn.focus("takes.note") end
			if e.name == "r" then attn.focus("takes.row") end
		end }, { ui.col({ grow = 1, minH = 0 }, {
			ui.text("heard " .. heard, {}),
			ui.field({ key = "takes.note", label = "Note" }),
			ui.editor({ key = "takes.steps", label = "Steps" }),
			ui.list({ key = "takes.agents", from = agents, rowHeight = 40 }),
		}) })
	end,
}
"#;

#[test]
fn an_agents_press_leaves_the_person_the_keyboard_and_its_next_key_reaches_the_row_it_went_to() {
    let mut state = drawing_state(None);
    let desktop = &mut state.desktops.as_mut().unwrap()[0];
    desktop.active_pane_id = "p0".into();
    desktop.panes[0].runtime_id = attn_protocol::TerminalID::new("r-p0");
    let mut world = drawn_by(ASKS_FOR_THE_KEYBOARD, state);
    let typed = |world: &mut World, when: &str| {
        let before = world.daemon.sent_of("pty_input").len();
        world.gesture(|app| app.type_text("x"));
        world.settle();
        let typed = world.daemon.sent_of("pty_input").len() - before;
        assert_eq!(typed, 1, "{when}");
    };
    typed(&mut world, "before the agent");
    for (key, missed) in [
        ("f", false),
        ("g", false),
        ("x", true),
        ("r", false),
        ("x", false),
    ] {
        let expected = if missed { json!([key]) } else { json!([]) };
        assert_eq!(agent_presses_keys(&mut world, &[key]), expected, "{key}");
        world.settle();
        typed(&mut world, key);
    }
    assert!(said(&world).contains("heard fgr[row]"), "{}", said(&world));
    agent_presses_part(&mut world, "note", Target::role("text-input").name("Note"));
    typed(&mut world, "after the agent's press on the field");
    agent_presses_part(&mut world, "steps", Target::key("takes.steps"));
    typed(&mut world, "after the agent's press on the editor");
}
