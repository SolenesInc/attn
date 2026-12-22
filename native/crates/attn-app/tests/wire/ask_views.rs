//! An ask that links a view: the Asks panel draws it beside the question as a tile draws it,
//! the keyboard moves into it and back, it takes the whole sheet and gives it back, and its
//! answers fill in the ask's draft, sent only with the ask.

use attn_app::Action;
use attn_protocol::{AskReference, DesktopTileContentMessage, ViewDocument, ViewPart};
use attn_testkit::{Request, Target, World};
use rune::{Key, KeyEvent, Mods};
use serde_json::json;

use super::asks::{
    api_working, ask, checked, has, open_sheet, prose, question, start, web_waiting,
};
use super::browser::press;

const VIEW: &str = "/tmp/web/switcher.md";
const STRIP: &str = "asks.panel.question";

/// Picks Flow B on b.
const SWITCHER: &str = r#"
local ui = require("@rune/ui")
local tile = require("@attn/tile")
local function onKey(e)
	if e.name == "b" then tile.answer("flow", "Flow B") end
end
return {
	render = function()
		return ui.keys({ keys = { { "b", "" } }, onKey = onKey }, {
			ui.text("Try the switcher, b picks Flow B"),
		})
	end,
}
"#;

fn switcher_ask() -> attn_protocol::Ask {
    let mut asked = ask(
        "a-flow",
        "web",
        "Which flow?",
        5,
        vec![
            prose(&format!("Try [the switcher]({VIEW}).")),
            question("flow", "one", "Which flow?", &["Flow A", "Flow B"]),
        ],
    );
    asked.references = Some(vec![AskReference {
        kind: "view".into(),
        text: VIEW.into(),
        path: VIEW.into(),
        host: None,
        line: 1,
    }]);
    asked
}

fn switcher() -> ViewDocument {
    let script: ViewPart = serde_json::from_value(json!({
        "name": "script",
        "line": 3,
        "script": {"file": "switcher.luau", "source": SWITCHER},
    }))
    .unwrap();
    ViewDocument {
        language: 1,
        parts: vec![script],
        ..ViewDocument::default()
    }
}

fn told(world: &World) -> Vec<Request> {
    world.daemon.sent_of("asks_view_show")
}

/// The home delivers the view at the place the app last named.
fn deliver(world: &mut World) {
    let place = told(world)
        .last()
        .cloned()
        .expect("the app names the view's place");
    world.daemon.emit(DesktopTileContentMessage {
        desktop_id: place["desktop_id"].as_str().unwrap().into(),
        tile_id: place["tile_id"].as_str().unwrap().into(),
        tile_kind: "markdown".into(),
        path: VIEW.into(),
        content: ":::script switcher.luau".into(),
        view: Some(switcher()),
        ..DesktopTileContentMessage::new()
    });
    world.settle();
}

fn says(world: &World, text: &str) -> bool {
    has(world, "asks.panel.view")
        && (world
            .screen()
            .descendants(Target::key("asks.panel.view"))
            .into_iter())
        .any(|n| n.name.as_deref().is_some_and(|name| name.contains(text)))
}

fn letter(world: &mut World, c: &str) {
    let c = c.to_owned();
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Text(c),
            mods: Mods::default(),
        })
    });
    world.settle();
}

fn on_the_view() -> World {
    let mut world = start(vec![switcher_ask()], vec![api_working(), web_waiting()]);
    open_sheet(&mut world);
    world.settle();
    world.gesture(|app| app.click(Target::key(VIEW)));
    world.settle();
    deliver(&mut world);
    world
}

#[test]
fn a_linked_view_draws_beside_the_question_and_its_answer_waits_in_the_draft_until_the_ask_is_sent()
{
    let mut world = on_the_view();
    let place = told(&world).last().cloned().unwrap();
    assert_eq!(place["path"], VIEW);
    assert_eq!(place["desktop_id"], "asks");
    assert!(says(&world, "Try the switcher"), "the panel draws the view");
    assert!(has(&world, "asks.ask"), "beside the question");
    let tile = place["tile_id"].as_str().unwrap();
    assert!(
        !has(&world, &format!("tile.{tile}.view.send")),
        "the view has no Send of its own"
    );

    press(&mut world, Action::TerminalFocusRight);
    world.settle();
    letter(&mut world, "b");
    assert!(
        checked(&world, "asks.q.flow.choice.1"),
        "the view's answer fills in the draft"
    );
    assert!(world.daemon.sent_of("view_answer").is_empty());
    assert!(
        world.daemon.sent_of("ask_answer").is_empty(),
        "nothing is sent"
    );

    press(&mut world, Action::TerminalToggleMaximize);
    world.settle();
    assert!(has(&world, STRIP), "the view takes the whole sheet");
    assert!(!has(&world, "asks.ask"));
    press(&mut world, Action::TerminalToggleMaximize);
    world.settle();
    assert!(!has(&world, STRIP));
    assert!(
        has(&world, "asks.ask"),
        "and gives the question its column back"
    );

    press(&mut world, Action::TerminalFocusLeft);
    world.settle();
    world.gesture(|app| app.press("mod+enter"));
    world.settle();
    let sent = world.daemon.sent_of("ask_answer");
    assert_eq!(sent.len(), 1, "the person sends the ask");
    assert_eq!(sent[0]["answers"][0]["key"], "flow");
    assert_eq!(sent[0]["answers"][0]["picked"], json!(["Flow B"]));
}

#[test]
fn closing_the_views_tab_tells_the_home_the_panel_shows_no_view() {
    let mut world = on_the_view();
    world.gesture(|app| app.click(Target::key("asks.panel.close-tab")));
    world.settle();
    let last = told(&world).last().cloned().unwrap();
    assert!(last.get("tile_id").is_none(), "no view: {last}");
    assert!(!says(&world, "Try the switcher"));
}

#[test]
fn closing_the_sheet_tells_the_home_the_view_is_gone_and_opening_it_names_the_view_again() {
    let mut world = on_the_view();
    let shown = told(&world).last().cloned().unwrap();
    open_sheet(&mut world);
    world.settle();
    assert!(!has(&world, "asks.ask"), "the sheet is closed");
    let last = told(&world).last().cloned().unwrap();
    assert!(last.get("tile_id").is_none(), "no view: {last}");

    open_sheet(&mut world);
    world.settle();
    let again = told(&world).last().cloned().unwrap();
    assert_eq!(again["tile_id"], shown["tile_id"]);
    assert_eq!(again["path"], VIEW);
}

fn focused(world: &World) -> Option<String> {
    world.screen().focused().and_then(|n| n.key)
}

#[test]
fn escape_leaves_the_views_script_then_gives_the_keyboard_back_to_the_question() {
    let mut world = on_the_view();
    let tile = told(&world).last().unwrap()["tile_id"]
        .as_str()
        .unwrap()
        .to_owned();
    press(&mut world, Action::TerminalFocusRight);
    world.settle();
    assert!(
        focused(&world).is_some_and(|key| key.contains(&tile) && key != "asks.panel.view"),
        "the view's script holds the keyboard"
    );

    world.gesture(|app| app.press("escape"));
    world.settle();
    assert_eq!(focused(&world).as_deref(), Some("asks.panel.view"));

    world.gesture(|app| app.press("escape"));
    world.settle();
    let back = focused(&world).unwrap_or_default();
    assert!(
        !back.starts_with("asks.panel") && !back.starts_with("tile."),
        "the question holds the keyboard again, not {back}"
    );
    assert!(has(&world, "asks.ask"), "and Asks stays open");
}

#[test]
fn a_non_scripted_view_beside_an_ask_takes_focus_and_returns_it_on_escape() {
    let mut world = start(vec![switcher_ask()], vec![api_working(), web_waiting()]);
    open_sheet(&mut world);
    world.settle();
    world.gesture(|app| app.click(Target::key(VIEW)));
    world.settle();
    let place = told(&world)
        .last()
        .cloned()
        .expect("the app names the view's place");
    let markdown: ViewPart = serde_json::from_value(json!({
        "name": "markdown",
        "line": 1,
        "markdown": {"text": [{"text": "Plain view beside the ask"}]},
    }))
    .unwrap();
    world.daemon.emit(DesktopTileContentMessage {
        desktop_id: place["desktop_id"].as_str().unwrap().into(),
        tile_id: place["tile_id"].as_str().unwrap().into(),
        tile_kind: "markdown".into(),
        path: VIEW.into(),
        content: "Plain view beside the ask".into(),
        view: Some(ViewDocument {
            language: 1,
            parts: vec![markdown],
            ..ViewDocument::default()
        }),
        ..DesktopTileContentMessage::new()
    });
    world.settle();
    assert!(
        says(&world, "Plain view beside the ask"),
        "the panel draws the non-scripted view"
    );

    press(&mut world, Action::TerminalFocusRight);
    world.settle();
    assert_eq!(
        focused(&world).as_deref(),
        Some("asks.panel.view"),
        "focusing a non-scripted view moves keyboard focus to asks.panel.view"
    );

    world.gesture(|app| app.press("escape"));
    world.settle();
    let back = focused(&world).unwrap_or_default();
    assert!(
        !back.starts_with("asks.panel") && !back.starts_with("tile."),
        "Escape returns focus to the question, not {back}"
    );
    assert!(has(&world, "asks.ask"), "and Asks stays open");
}
