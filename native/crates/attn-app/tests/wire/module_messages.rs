use std::collections::BTreeMap;
use std::time::Duration;

use attn_protocol::{ModuleScreen, ModuleSourceEvent, ProfileID, TilePoint, TileRequestMessage};
use attn_testkit::{Answer, Request, Target, World};
use base64::Engine as _;
use serde_json::{Value, json};

use super::module_screens::{in_a_tile_beside_an_agent_with, says};

const BOARD: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local said = "nothing"
local function send(more)
	local message = { id = "a1", text = "add a database" }
	for field, value in more or {} do
		message[field] = value
	end
	local result = attn.run("agent.message", message)
	said = result.outcome .. (if result.reason then `: {result.reason}` else "")
end
local BUTTONS = {
	{ "Send", function() send() end },
	{ "Picture", function() send({ picture = true }) end },
	{ "Spawned", function() task.spawn(send) end },
	{ "Delayed", function() task.delay(1, send) end },
	{ "Waited", function()
		task.wait(1)
		send()
	end },
	{ "Stranger", function() send({ id = "zz" }) end },
	{ "Empty", function() send({ text = " " }) end },
	{ "Leave", function()
		task.spawn(attn.run, "ui.openSettings", {})
		send()
	end },
}
attn.focus("board.keys")
if START then
	task.delay(1, send)
end
return {
	render = function()
		local children = { ui.text(said, { key = "board.said" }) }
		for _, button in BUTTONS do
			table.insert(children, ui.button({ key = `board.{button[1]}`, label = button[1], onPress = button[2] }))
		end
		return ui.keys({ key = "board.keys", keys = { { "s", "send" } }, onKey = function() send() end }, {
			ui.col({ grow = 1, minH = 0 }, children),
		})
	end,
}
"#;

/// Answers each message to an agent, and its picture, as the home does.
pub(super) fn take_messages(world: &World) {
    world.daemon.on("attachment_put", |put| {
        let bytes = (base64::engine::general_purpose::STANDARD)
            .decode(put["data_base64"].as_str().unwrap())
            .unwrap();
        let next = put["offset"].as_u64().unwrap() + bytes.len() as u64;
        json!({"event": "attachment_result", "request_id": put["request_id"], "profile_id": "work",
            "success": true, "result": {"upload": {"next_offset": next}}})
    });
    world.daemon.on("quick_capture_send", |sent| {
        json!({"event": "quick_capture_result", "request_id": sent["request_id"], "profile_id": "work",
            "success": true, "result": {}})
    });
}

fn board(script: &str) -> World {
    let module = ModuleSourceEvent {
        module: "board".into(),
        title: "Board of plans".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("board.luau".to_owned(), script.to_owned())]),
        screens: vec![ModuleScreen {
            name: "board".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("board.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    };
    let world = in_a_tile_beside_an_agent_with(module, &[]);
    take_messages(&world);
    world
}

fn the_board() -> World {
    board(&BOARD.replace("START", "false"))
}

fn click(world: &mut World, button: &str) {
    world.gesture(|app| app.click(Target::role("button").name(button)));
}

fn outcome(world: &mut World) -> String {
    world.settle_until("the board hears the outcome", |world| {
        says(world, "board.said").is_some_and(|said| said != "nothing")
    });
    says(world, "board.said").unwrap()
}

fn sent(world: &World) -> Vec<Request> {
    let mut sent = world.daemon.sent_of("quick_capture_send");
    sent.extend(world.daemon.sent_of("attachment_put"));
    sent
}

fn assert_refused(world: &mut World, reason: &str) {
    let said = outcome(world);
    assert!(said.starts_with("refused: "), "{said}");
    assert!(said.contains(reason), "{said}");
    assert!(sent(world).is_empty(), "{:?}", sent(world));
}

fn agent_presses(world: &mut World, with: TileRequestMessage) {
    let answer = world.agent_asks(TileRequestMessage {
        request_id: "press".into(),
        desktop_id: "d1".into(),
        tile_id: "module-tile".into(),
        action: attn_protocol::TileAction::Press,
        ..with
    });
    let answer = answer.expect("the window answers the agent");
    assert_eq!(answer["success"], true, "{answer}");
}

#[test]
fn the_persons_press_sends_an_agent_a_message_with_a_picture_of_the_tile() {
    let mut world = the_board();
    click(&mut world, "Picture");
    assert_eq!(outcome(&mut world), "ok");

    let [send] = <[Request; 1]>::try_from(world.daemon.sent_of("quick_capture_send")).unwrap();
    assert_eq!(send["content"], "add a database");
    assert_eq!(send["module"], "Board of plans");
    assert_eq!(send["profile_id"], "work");
    assert_eq!(
        send["mailbox"],
        json!({"kind": "session", "session_id": "a1"})
    );
    let [put] = <[Request; 1]>::try_from(world.daemon.sent_of("attachment_put")).unwrap();
    assert_eq!(send["attachment_ids"], json!([put["attachment_id"]]));
    let owner = json!({"kind": "quick_capture", "id": send["capture_id"]});
    assert_eq!(put["owner"], owner);
    let png = (base64::engine::general_purpose::STANDARD)
        .decode(put["data_base64"].as_str().unwrap())
        .unwrap();
    let picture = image::load_from_memory(&png).unwrap().to_rgba8();
    let screen = world.screen();
    let [_, _, w, h] = (screen.bounds(Target::key("module.module-tile.body"))).unwrap();
    assert_eq!(picture.dimensions(), (w.round() as u32, h.round() as u32));
    assert!(picture.pixels().all(|pixel| pixel.0[3] == 255));
}

#[test]
fn a_key_and_a_task_that_the_press_starts_at_once_send_too() {
    let mut world = the_board();
    click(&mut world, "Spawned");
    assert_eq!(outcome(&mut world), "ok");
    assert_eq!(world.daemon.sent_of("quick_capture_send").len(), 1);

    world.gesture(|app| app.press("s"));
    world.settle_until("the key sends again", |world| {
        world.daemon.sent_of("quick_capture_send").len() == 2
    });
}

#[test]
fn a_timer_and_a_task_that_outlived_its_press_send_nothing() {
    let reason = "Only the person's own click or key";
    let mut world = board(&BOARD.replace("START", "true"));
    world.advance(Duration::from_secs(2));
    assert_refused(&mut world, reason);
    for button in ["Delayed", "Waited"] {
        let mut world = the_board();
        click(&mut world, button);
        world.advance(Duration::from_secs(2));
        assert_refused(&mut world, reason);
    }
}

#[test]
fn an_agents_click_and_key_send_nothing() {
    let reason = "Only the person's own click or key";
    let mut world = the_board();
    let screen = world.screen();
    let [x, y, w, h] = screen.bounds(Target::key("board.Send")).unwrap();
    let [left, top, ..] = (screen.bounds(Target::key("module.module-tile.body"))).unwrap();
    let at = TilePoint {
        x: f64::from(x - left + w / 2.0),
        y: f64::from(y - top + h / 2.0),
    };
    let click = TileRequestMessage {
        at: Some(at),
        ..TileRequestMessage::new()
    };
    agent_presses(&mut world, click);
    assert_refused(&mut world, reason);

    let mut world = the_board();
    let keys = TileRequestMessage {
        keys: Some(vec!["s".into()]),
        ..TileRequestMessage::new()
    };
    agent_presses(&mut world, keys);
    assert_refused(&mut world, reason);
}

#[test]
fn a_screen_the_person_does_not_see_sends_nothing() {
    let mut world = the_board();
    click(&mut world, "Leave");
    assert_eq!(says(&world, "board.said"), None);
    world.gesture(|app| app.press("escape"));
    assert_refused(&mut world, "does not see this screen");
}

#[test]
fn a_message_without_words_or_for_no_agent_of_the_profile_is_refused() {
    for (button, reason) in [("Stranger", "No agent zz"), ("Empty", "needs text")] {
        let mut world = the_board();
        click(&mut world, button);
        assert_refused(&mut world, reason);
    }
}

#[test]
fn a_message_the_home_refuses_lets_go_of_its_picture_and_says_why() {
    let mut world = the_board();
    world.daemon.on("quick_capture_send", |sent| {
        json!({"event": "quick_capture_result", "request_id": sent["request_id"], "profile_id": "work",
            "success": false, "error": "session a1 is a shell"})
    });
    click(&mut world, "Picture");
    assert_eq!(outcome(&mut world), "refused: session a1 is a shell");
    let put: Value = world.daemon.sent_of("attachment_put")[0]["attachment_id"].clone();
    world.settle_until("the picture is let go of", |world| {
        !world.daemon.sent_of("attachment_discard").is_empty()
    });
    assert_eq!(
        world.daemon.sent_of("attachment_discard")[0]["attachment_id"],
        put
    );
}

#[test]
fn a_lost_home_says_whether_the_message_may_have_arrived() {
    let mut world = the_board();
    world
        .daemon
        .answer_in_turn("quick_capture_send", [Answer::Hold]);
    click(&mut world, "Send");
    world.settle_until("the message goes out", |world| !sent(world).is_empty());
    world.daemon.refuse_connections(true);
    world.daemon.disconnect();
    let said = outcome(&mut world);
    assert!(said.starts_with("unknown: "), "{said}");
    assert!(said.contains("may have arrived"), "{said}");

    click(&mut world, "Send");
    world.settle_until("the board hears of the second", |world| {
        says(world, "board.said").is_some_and(|said| said.contains("nothing was sent"))
    });
    assert_eq!(sent(&world).len(), 1);
}
