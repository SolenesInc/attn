use std::collections::BTreeMap;

use attn_protocol::{
    Bot, BotVersionsMessage, BotsUpdatedMessage, GardenSeedsUpdatedMessage, InitialStateMessage,
    ModuleDataChange, ModuleDataChangedEvent, ModuleLocalData, ModuleRemovedEvent, ModuleScreen,
    ModuleSourceEvent,
};
use attn_testkit::{Answer, Daemon, Node, Target, World};
use rune::Key;
use serde_json::{Value, json};

use super::bots::with_bots;
use super::chat_tile::{
    COMPOSER, SESSION, chat_session, emit, focused, idle, press, shown, start_with, timeline,
};
use super::garden::seed;
use super::module_kept_data::every_module;
use super::module_screens::tiles_the_home_holds;

const PINNED: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		local subject = attn.subject()
		return ui.col({}, {
			ui.text(`pinned {subject.seed or subject.bot}`, { key = "pinned.seed" }),
			ui.field({ key = "pinned.note", label = "Note" }),
		})
	end,
}
"#;

fn with_modules(mut message: InitialStateMessage) -> InitialStateMessage {
    let settings = message.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "true".into());
    message
}

fn notes() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "notes".into(),
        profile_id: "work".into(),
        version: 1,
        files: BTreeMap::from([("pinned.luau".to_owned(), PINNED.to_owned())]),
        screens: vec![ModuleScreen {
            name: "pinned".into(),
            place: "chat".into(),
            script: Some("pinned.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn rows() -> Value {
    json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Pin the flaky tests"},
        {"_tag": "assistant", "id": "a1", "entry": 2, "text": "Pinned."},
        {"_tag": "card", "id": "card/k1", "entry": 4, "module": "notes", "screen": "pinned",
         "subject": {"seed": "s-1"}, "text": "Pinned Clean up the flaky tests"},
    ])
}

fn says(world: &World, words: &str) -> bool {
    (world.screen().descendants(Target::key("tile.c")).iter()).any(|node| {
        [&node.name, &node.value]
            .into_iter()
            .flatten()
            .any(|said| said.contains(words))
    })
}

fn drawn(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("pinned.seed"))
        .and_then(|node| node.name.or(node.value))
}

fn note(world: &World) -> Option<Node> {
    let screen = world.screen();
    screen.find(Target::key("pinned.note"))?;
    (screen.descendants(Target::key("pinned.note")).into_iter())
        .find(|node| node.role == "text-input")
}

fn note_focused(world: &World) -> bool {
    note(world).is_some_and(|field| field.is("focused"))
}

fn seed_arrives(world: &mut World) {
    world.daemon.emit(GardenSeedsUpdatedMessage {
        profile_id: "work".into(),
        total: 1,
        seeds: vec![seed("s-1", "Clean up the flaky tests")],
        ..GardenSeedsUpdatedMessage::new()
    });
    world.settle();
}

#[test]
fn a_card_shows_its_text_line_until_its_seed_arrives_then_draws_its_screen_without_the_keyboard_and_its_text_again_once_its_module_is_gone()
 {
    let mut world = start_with(Daemon::scripted(), chat_session(None), with_modules);
    world.open_desktop();
    world.daemon.emit(notes());
    world.settle();
    emit(&mut world, 1, true, timeline(rows(), idle()));
    assert!(
        says(&world, "Pinned Clean up the flaky tests"),
        "before its seed arrives the card shows its text line"
    );
    assert_eq!(drawn(&world), None);

    seed_arrives(&mut world);
    world.settle_until("the card draws its screen for its seed", |world| {
        drawn(world).as_deref() == Some("pinned s-1")
    });
    assert!(
        !says(&world, "Pinned Clean up the flaky tests"),
        "a drawn card shows no text line"
    );
    assert!(
        note(&world).is_some() && !note_focused(&world),
        "drawing a card takes no keyboard"
    );

    world.gesture(|app| app.click(Target::key("pinned.note")));
    world.settle();
    assert!(
        note_focused(&world),
        "a click gives the card's field the keyboard"
    );
    press(&mut world, Key::Escape);
    assert_eq!(
        focused(&world).as_deref(),
        Some(COMPOSER),
        "Escape from the card ends at the chat's composer"
    );

    world.daemon.emit(ModuleRemovedEvent {
        module: "notes".into(),
        profile_id: "work".into(),
        ..ModuleRemovedEvent::new()
    });
    world.settle_until(
        "with its module gone the card shows its text line",
        |world| drawn(world).is_none() && says(world, "Pinned Clean up the flaky tests"),
    );
}

#[test]
fn a_card_placed_while_a_chat_works_leaves_its_calls_folded_into_the_live_line() {
    let call = |id: &str, entry: i64, said: &str, status: &str| {
        json!({"_tag": "call", "id": id, "entry": entry, "kind": "execute", "name": "Bash",
               "subject": said, "summary": said, "status": status, "ms": 40})
    };
    let mut world = start_with(Daemon::scripted(), chat_session(None), with_modules);
    world.open_desktop();
    let mut working = idle();
    working["status"] = json!("working");
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Pin the flaky tests"},
        call("c1", 2, "List the tests", "done"),
        call("c2", 4, "Run the tests", "running"),
        {"_tag": "card", "id": "card/k1", "entry": 3, "module": "notes", "screen": "pinned",
         "subject": {"seed": "s-1"}, "text": "Pinned Clean up the flaky tests"},
    ]);
    emit(&mut world, 1, true, timeline(rows, working));

    assert_eq!(shown(&world), ["u1", "card/k1"], "{}", world.screen());
    for words in ["Run the tests", "2 calls"] {
        assert!(says(&world, words), "no {words}: {}", world.screen());
    }
}

#[test]
fn a_home_that_restarted_hears_again_which_card_shows_and_that_its_module_is_gone() {
    let mut world = start_with(Daemon::scripted(), chat_session(None), with_modules);
    world.open_desktop();
    world.daemon.emit(notes());
    seed_arrives(&mut world);
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world.settle_until("the home hears the card shows its screen", |world| {
        tiles_the_home_holds(world, 0).len() == 1
    });
    let shown = tiles_the_home_holds(&world, 0);

    let restarted = world.daemon.sent().len();
    world.reconnect();
    world.settle();
    world.daemon.emit(notes());
    seed_arrives(&mut world);
    world.settle_until(
        "the restarted home hears the card shows its screen",
        |world| tiles_the_home_holds(world, restarted) == shown,
    );

    world.daemon.emit(ModuleRemovedEvent {
        module: "notes".into(),
        profile_id: "work".into(),
        ..ModuleRemovedEvent::new()
    });
    world.settle_until(
        "the home holds no report once its module is gone",
        |world| tiles_the_home_holds(world, restarted).is_empty(),
    );
}

#[test]
fn a_card_for_a_bot_draws_its_screen_once_the_app_holds_the_bot() {
    let mut world = start_with(Daemon::scripted(), chat_session(None), |state| {
        with_bots(with_modules(state), true)
    });
    world.open_desktop();
    world.daemon.emit(notes());
    world.settle();
    let card = json!([
        {"_tag": "card", "id": "card/k1", "entry": 1, "module": "notes", "screen": "pinned",
         "subject": {"bot": "b-1"}, "text": "Pinned for Ledger"},
    ]);
    emit(&mut world, 1, true, timeline(card, idle()));
    assert!(says(&world, "Pinned for Ledger"));
    assert_eq!(drawn(&world), None);

    world.daemon.emit(BotsUpdatedMessage {
        profile_id: "work".into(),
        bots: vec![Bot {
            id: "b-1".into(),
            profile_id: "work".into(),
            name: "Ledger".into(),
            ..Bot::default()
        }],
        ..BotsUpdatedMessage::new()
    });
    world.settle_until("the app asks for the versions the bot carries", |world| {
        world.daemon.sent_of("bot_versions_get").len() == 1
    });
    assert_eq!(drawn(&world), None);
    world.daemon.emit(BotVersionsMessage {
        bot: "b-1".into(),
        ..BotVersionsMessage::new()
    });
    world.settle_until("the card draws its screen for its bot", |world| {
        drawn(world).as_deref() == Some("pinned b-1")
    });
}

#[test]
fn a_card_whose_screen_is_not_a_chat_screen_or_whose_modules_are_off_shows_its_text_line() {
    let mut world = start_with(Daemon::scripted(), chat_session(None), |state| state);
    world.open_desktop();
    world.daemon.emit(notes());
    seed_arrives(&mut world);
    emit(&mut world, 1, true, timeline(rows(), idle()));
    assert!(says(&world, "Pinned Clean up the flaky tests"));
    assert_eq!(
        drawn(&world),
        None,
        "with modules off no card draws its screen"
    );

    let mut world = start_with(Daemon::scripted(), chat_session(None), with_modules);
    world.open_desktop();
    let mut tile = notes();
    tile.screens[0].place = "tile".into();
    world.daemon.emit(tile);
    seed_arrives(&mut world);
    emit(&mut world, 1, true, timeline(rows(), idle()));
    assert!(says(&world, "Pinned Clean up the flaky tests"));
    assert_eq!(
        drawn(&world),
        None,
        "a screen whose place is a tile never draws as a card"
    );
}

const KEPT: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local pressed = 0
return {
	render = function()
		local read = store.read
		return ui.col({}, {
			ui.text(`pressed {pressed} window {read.value("window") or "-"} machine {read.value("machine") or "-"}`, { key = "pinned.seed" }),
			ui.button({ key = "pinned.press", label = "Press", onPress = function()
				pressed += 1
				store.put("window", "seen")
				store.put("machine", "kept")
			end }),
		})
	end,
}
"#;

#[test]
fn a_card_keeps_its_window_and_machine_data_and_its_screen_across_a_reconnect() {
    let mut keeping = notes();
    keeping.files = BTreeMap::from([("pinned.luau".to_owned(), KEPT.to_owned())]);
    keeping.local_data = ["machine", "window"]
        .map(|place| ModuleLocalData {
            name: place.into(),
            r#in: place.into(),
        })
        .into();
    let mut world = start_with(Daemon::scripted(), chat_session(None), with_modules);
    world.open_desktop();
    world.daemon.emit(every_module(vec![keeping.clone()]));
    seed_arrives(&mut world);
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world.settle_until("the card draws its screen", |world| drawn(world).is_some());
    world.gesture(|app| app.click(Target::key("pinned.press")));
    world.settle_until("the card reads what its press kept", |world| {
        drawn(world).as_deref() == Some("pressed 1 window seen machine kept")
    });

    world.reconnect();
    world.daemon.emit(every_module(vec![keeping]));
    seed_arrives(&mut world);
    world.settle();
    assert_eq!(
        drawn(&world).as_deref(),
        Some("pressed 1 window seen machine kept")
    );
}

const SAID: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
return {
	render = function()
		local said = store.read.value("said")
		if said == "break" then
			error("the note is torn")
		end
		if said == "empty" then
			return ui.col({})
		end
		return said and ui.col({}, { ui.text(said, { key = "pinned.seed" }) })
	end,
}
"#;

fn says_next(world: &mut World, said: Option<&str>) {
    world.daemon.emit(ModuleDataChangedEvent {
        module: "notes".into(),
        profile_id: "work".into(),
        changes: vec![ModuleDataChange {
            path: vec!["said".into()],
            value: said.map(Value::from),
        }],
        ..ModuleDataChangedEvent::new()
    });
}

#[test]
fn a_card_whose_render_returns_nil_shows_its_text_line_at_rest_and_its_screen_once_it_draws_again()
{
    let line = "Pinned Clean up the flaky tests";
    let mut noted = notes();
    noted.files = BTreeMap::from([("pinned.luau".to_owned(), SAID.to_owned())]);
    let mut world = start_with(Daemon::scripted(), chat_session(None), with_modules);
    world.open_desktop();
    world.daemon.emit(noted);
    seed_arrives(&mut world);
    says_next(&mut world, Some("first note"));
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world.settle_until("the card draws its screen", |world| {
        drawn(world).as_deref() == Some("first note") && !says(world, line)
    });

    says_next(&mut world, None);
    world.settle_until("nil shows the text line", |world| {
        drawn(world).is_none() && says(world, line)
    });
    world.settle();
    let at_rest = (world.runtime().stats.commits, world.runtime().paint_count());
    world.settle();
    assert_eq!(
        (world.runtime().stats.commits, world.runtime().paint_count()),
        at_rest,
        "a card at its text line draws nothing while idle"
    );

    says_next(&mut world, Some("second note"));
    world.settle_until("the screen comes back with its data", |world| {
        drawn(world).as_deref() == Some("second note") && !says(world, line)
    });

    says_next(&mut world, Some("empty"));
    world.settle_until("an empty element leaves an empty card", |world| {
        drawn(world).is_none() && !says(world, line)
    });

    says_next(&mut world, Some("break"));
    world.settle_until("an error in render shows on the card", |world| {
        says(world, "the note is torn") && !says(world, line)
    });
    says_next(&mut world, None);
    world.settle_until("nil after an error shows the text line", |world| {
        says(world, line) && !says(world, "the note is torn")
    });
    assert_eq!(
        (world.daemon.sent_of("module_screen_report").iter())
            .rfind(|r| r["tile_id"] == "sess-chat/card/k1")
            .map(|r| (r["runs"].clone(), r["problem"].clone())),
        Some((json!(true), Value::Null)),
        "the home hears no problem from a render that returned nil"
    );
}

fn reports(world: &World) -> Vec<bool> {
    (world.daemon.sent_of("module_screen_report").iter())
        .filter(|r| r["desktop_id"] == "module.chat" && r["tile_id"] == "sess-chat/card/k1")
        .map(|r| r["runs"].as_bool().unwrap_or_default())
        .collect()
}

#[test]
fn a_card_s_script_runs_while_the_card_is_in_view_and_stops_once_the_chat_scrolls_it_away() {
    let mut world = start_with(Daemon::scripted(), chat_session(None), with_modules);
    world.open_desktop();
    world.daemon.emit(notes());
    seed_arrives(&mut world);
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world.settle_until("the card in view runs its script", |world| {
        reports(world) == [true]
    });

    let mut more = rows().as_array().cloned().unwrap_or_default();
    more.extend((0..80).map(|n| json!({"_tag": "assistant", "id": format!("later-{n}"), "entry": 10 + n, "text": format!("Later answer {n}")})));
    emit(&mut world, 2, true, timeline(Value::Array(more), idle()));
    world.settle_until("the card scrolled out of view stops its script", |world| {
        reports(world) == [true, false]
    });
    assert_eq!(drawn(&world), None);
}

#[test]
fn a_card_among_the_turns_that_a_go_back_set_aside_opens_inside_the_card_of_the_go_back() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_rows", [Answer::Rows(json!({"rows": rows()}))]);
    let mut world = start_with(daemon, chat_session(None), with_modules);
    world.open_desktop();
    world.daemon.emit(notes());
    seed_arrives(&mut world);
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world.settle_until("the card draws its screen", |world| drawn(world).is_some());
    let [stood, ..] = world.rect(&format!("tile.{SESSION}/card/k1.render"));

    let went_back = json!([
        {"_tag": "went_back", "id": "g5", "entry": 5, "turns": 1, "brings_back": true},
        {"_tag": "user", "id": "u6", "entry": 6, "text": "Pin them again"},
    ]);
    emit(&mut world, 2, true, timeline(went_back, idle()));
    assert_eq!(drawn(&world), None);
    world.gesture(|app| app.click(Target::key("tile.c.chat.aside.g5")));
    world.settle_until("Read shows the card", |world| drawn(world).is_some());
    let [stands, ..] = world.rect(&format!("tile.{SESSION}/card/k1.render"));
    assert!(
        stands > stood,
        "it stands in from the go-back's edge: {stood} and then {stands}"
    );
}
