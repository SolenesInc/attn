//! attn's Bots section, driven the same way in attn's own sidebar and in the Sessions module's
//! screen that replaces it.

use attn_protocol::{
    Ask, AsksUpdatedMessage, AutomationState, AutomationStatesMessage, Bot, BotLineMention,
    BotsUpdatedMessage, GardenSeedsChangedMessage, InitialStateMessage, Seed, Session,
    SessionRegisteredMessage, SessionStateChangedMessage, SettingsUpdatedMessage,
};
use attn_testkit::tree::row;
use attn_testkit::{Answer, Node, Target, World};
use rune::Key;
use serde_json::{Value, json};

use super::asks::{ask, cache_store};
use super::bots::{
    arrangement, bot, bot_desktop, bot_session, change_profile, deliver_empty_chat, routine_chat,
    with_bots,
};
use super::chat_tile::press_chord;
use super::module_kept_data::every_module_of;
use super::module_sidebar_actions::{MODULE_SCREEN, click, has, sent, started, started_sized};
use super::modules::the_sessions_module;
use super::queue::{one_desktop, plain, turn};
use super::sidebar::session;
use super::terminal_ids::{MAPPER, SEED, mapped, mapper, resolves};

const SIDEBARS: [&str; 2] = ["", MODULE_SCREEN];
const FIELD: &str = "sidebar.bots.name";
const REFUSAL: &str = "sidebar.bots.make.error";

fn bots() -> InitialStateMessage {
    let mut initial = with_bots(
        one_desktop(vec![
            turn("a1", 5),
            bot_session("s-scout", "scout", "Scout", "working"),
            bot_session("s-ledger", "ledger", "Ledger", "idle"),
            bot_session("s-atlas", "atlas", "Atlas", "idle"),
        ]),
        true,
    );
    initial.bots = Some(vec![
        bot("scout", "Scout", "s-scout"),
        bot("ledger", "Ledger", "s-ledger"),
        bot("atlas", "Atlas", "s-atlas"),
    ]);
    initial
}

fn keyboard_on_the_plus(world: &World) -> bool {
    (world.screen().focused()).is_some_and(|node| node.name.as_deref() == Some("Make a bot"))
}

fn press_the_plus(world: &mut World) {
    world.gesture(|app| app.click(Target::role("button").name("Make a bot")));
    world.settle();
}

fn press(world: &mut World, key: Key) {
    world.gesture(|app| app.key(plain(key)));
    world.settle();
}

fn on_make(world: &World) -> bool {
    (world.screen().focused()).is_some_and(|node| node.name.as_deref() == Some("Make"))
}

/// The open name card as a person reads it.
fn card(world: &World) -> Value {
    let field = (world.screen().find(Target::key(FIELD))).expect("the name card is open");
    let make = (world.screen().find(Target::key("sidebar.bots.make"))).expect("it has a Make");
    json!({
        "name": field.value.unwrap_or_default(),
        "keyboard": field.states.iter().any(|s| s == "focused"),
        "busy": make.is("disabled"),
        "refused": world.screen().find(Target::key(REFUSAL)).and_then(|n| n.name),
    })
}

fn in_each_sidebar(initial: fn() -> InitialStateMessage, drive: impl Fn(&mut World, &str)) {
    for screen in SIDEBARS {
        let mut world = started(initial(), screen);
        let place = if screen.is_empty() {
            "attn's sidebar"
        } else {
            "the Sessions module"
        };
        drive(&mut world, place);
    }
}

fn said_by_row(world: &World, bot: &str, part: &str) -> Option<String> {
    let key = format!("sidebar.bot.{bot}.{part}");
    let list = Target::key("sidebar.bots.list");
    let mut nodes = world.screen().descendants(list).into_iter();
    let part = nodes.find(|node| node.key.as_deref().is_some_and(|k| k.ends_with(&key)));
    part.and_then(|node| node.name)
}

#[test]
fn the_plus_opens_an_empty_name_card_and_escape_cancel_or_the_plus_closes_it() {
    in_each_sidebar(bots, |world, place| {
        for how in ["Escape", "Cancel", "the plus"] {
            press_the_plus(world);
            let empty = json!({ "name": "", "keyboard": true, "busy": false, "refused": null });
            assert_eq!(card(world), empty, "{place}, before {how}");
            world.gesture(|app| app.type_text("Rent"));
            assert_eq!(card(world)["name"], "Rent", "{place}");
            match how {
                "Escape" => press(world, Key::Escape),
                "Cancel" => click(world, "sidebar.bots.cancel"),
                _ => press_the_plus(world),
            }
            assert!(!has(world, FIELD), "{how} closes the card in {place}");
            assert!(keyboard_on_the_plus(world), "{place}, after {how}");
        }
        assert!(world.daemon.sent_of("bot_new").is_empty(), "{place}");
    });
}

#[test]
fn a_name_card_shows_that_it_is_busy_and_why_a_name_was_refused_then_closes_on_the_bot_it_made() {
    in_each_sidebar(bots, |world, place| {
        world
            .daemon
            .answer_in_turn("bot_new", [Answer::Hold, Answer::Hold]);
        press_the_plus(world);
        for by in ["the keyboard", "the pointer"] {
            if by == "the pointer" {
                click(world, "sidebar.bots.make");
            } else {
                while !on_make(world) {
                    press(world, Key::Tab);
                }
                press(world, Key::Text(" ".into()));
            }
            let refused =
                json!({ "name": "", "keyboard": true, "busy": false, "refused": "Enter a name." });
            assert_eq!(card(world), refused, "{place}, by {by}");
        }
        assert!(world.daemon.sent_of("bot_new").is_empty(), "{place}");

        world.gesture(|app| app.type_text(" Atlas"));
        assert_eq!(card(world)["refused"], json!(null), "{place}");
        press(world, Key::Enter);
        assert_eq!(card(world)["busy"], true, "{place}");
        press(world, Key::Enter);
        assert_eq!(
            sent(world, "bot_new", &["name"]),
            json!([{ "name": "Atlas" }]),
            "{place} asks once"
        );
        let asked = world.daemon.sent_of("bot_new")[0].clone();
        let taken = "A bot named Atlas already exists.";
        world.daemon.reply_to(
            &asked,
            json!({ "event": "command_outcome", "outcome": "refused", "reason": taken }),
        );
        world.settle();
        let refused =
            json!({ "name": " Atlas", "keyboard": true, "busy": false, "refused": taken });
        assert_eq!(card(world), refused, "{place}");

        world.gesture(|app| app.type_text("2"));
        assert_eq!(card(world)["refused"], json!(null), "{place}");
        press(world, Key::Enter);
        let asked = world.daemon.sent_of("bot_new")[1].clone();
        world.daemon.reply_to(
            &asked,
            json!({ "event": "command_outcome", "outcome": "ok" }),
        );
        world.daemon.emit(SessionRegisteredMessage {
            session: bot_session("s-atlas2", "atlas2", "Atlas2", "idle"),
            ..SessionRegisteredMessage::new()
        });
        world.daemon.emit(BotsUpdatedMessage {
            profile_id: "work".into(),
            bots: vec![bot("atlas2", "Atlas2", "s-atlas2")],
            ..BotsUpdatedMessage::new()
        });
        world.settle();
        assert!(!has(world, FIELD), "the bot is made in {place}");
        let shown = world.daemon.sent_of("desktop_show_session");
        assert_eq!(shown[0]["session_id"], "s-atlas2", "{place} opens its chat");
        let chat = bot_desktop("s-atlas2", "Atlas2", &[], 2);
        world.daemon.reply_to(&shown[0], arrangement(chat));
        world.settle();
        deliver_empty_chat(world, "s-atlas2");
        let keyboard = world.screen().focused().and_then(|node| node.key);
        assert_eq!(
            keyboard.as_deref(),
            Some("tile.p-bot.chat.composer"),
            "{place} hands the keyboard to the bot's chat"
        );
        press_the_plus(world);
        assert_eq!(card(world)["name"], "", "{place}");
    });
}

#[test]
fn a_name_card_shows_a_refusal_again_for_the_next_name_refused_in_the_same_words() {
    in_each_sidebar(bots, |world, place| {
        let taken = "A bot has that name.";
        world.daemon.on("bot_new", move |request| {
            vec![json!({
                "event": "command_outcome",
                "request_id": request["request_id"],
                "outcome": "refused",
                "reason": taken
            })]
        });
        press_the_plus(world);
        for _ in 0..2 {
            world.gesture(|app| app.type_text("x"));
            assert_eq!(card(world)["refused"], json!(null), "{place}");
            press(world, Key::Enter);
            assert_eq!(card(world)["refused"], taken, "{place}");
        }

        world.daemon.disconnect();
        world.settle();
        world.gesture(|app| app.type_text("x"));
        press(world, Key::Enter);
        let away = card(world)["refused"].clone();
        assert_ne!(away, json!(null), "{place}, away from the home");
        world.gesture(|app| app.type_text("x"));
        assert_eq!(card(world)["refused"], json!(null), "{place}");
        press(world, Key::Enter);
        assert_eq!(card(world)["refused"], away, "{place}, away from the home");
    });
}

#[test]
fn a_name_card_looks_busy_as_soon_as_its_name_is_sent() {
    in_each_sidebar(bots, |world, place| {
        world.daemon.answer_in_turn("bot_new", [Answer::Hold]);
        press_the_plus(world);
        world.gesture(|app| app.type_text("Atlas"));
        world.input_at_rest(|app| app.key(plain(Key::Enter)));
        assert_eq!(card(world)["busy"], true, "{place}");
    });
}

#[test]
fn the_rows_slide_to_make_room_for_the_name_card_and_back() {
    in_each_sidebar(bots, |world, place| {
        for act in ["open", "close"] {
            let rec = world.record(60.0, 0.5, |_, app| {
                app.click(Target::role("button").name("Make a bot"));
            });
            let rows = (rec.tracks.iter())
                .find(|track| track.path.ends_with("sidebar.bots.list"))
                .expect("the rows are drawn");
            let tops: Vec<f32> = rows.frames.iter().map(|(_, drawn)| drawn.rect[1]).collect();
            let (from, to) = (tops[0], tops[tops.len() - 1]);
            assert_ne!(from, to, "{act} in {place}");
            let between = from.min(to) + 1.0..from.max(to) - 1.0;
            assert!(
                tops.iter().any(|top| between.contains(top)),
                "{act} in {place} jumps: {tops:?}"
            );
        }
    });
}

#[test]
fn a_change_of_profile_closes_the_modules_name_card_for_good() {
    let mut settings = bots().settings.unwrap_or_default();
    settings.extend([
        ("modules_enabled".into(), "true".into()),
        ("queue_mode_enabled".into(), "true".into()),
        ("sidebar.screen".into(), MODULE_SCREEN.into()),
    ]);
    let mut world = started(bots(), MODULE_SCREEN);
    press_the_plus(&mut world);
    assert!(has(&world, FIELD));
    for profile in ["home", "work"] {
        change_profile(&mut world, profile);
        world.daemon.emit(SettingsUpdatedMessage {
            settings: Some(settings.clone()),
            ..SettingsUpdatedMessage::new()
        });
        world.daemon.emit(every_module_of(
            profile,
            [(the_sessions_module(), Value::Null)],
        ));
        world.settle();
        let shown = ["module.sidebar", FIELD].map(|key| has(&world, key));
        assert_eq!(shown, [true, false], "in {profile}");
    }
}

fn with_the_sessions_tile(popped: bool) -> InitialStateMessage {
    let mut initial = bots();
    let desktop = (initial.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let beside: Value = serde_json::from_str(&desktop.tree_json).expect("a tree");
    let mut tile = json!({"type": "tile", "tile_id": "tile-sessions", "tile_kind": "module",
        "tile_params": json!({"module": "sessions", "screen": "sessions"}).to_string()});
    if popped {
        tile["window"] = json!({"x": 60.0, "y": 60.0, "width": 600.0, "height": 700.0});
    }
    desktop.tree_json = row([beside, tile]).to_string();
    initial
}

fn in_the_tile(node: &Node) -> bool {
    (node.key.as_deref()).is_some_and(|key| key.contains("tile-sessions"))
}

#[test]
fn the_plus_of_the_sessions_screen_in_a_tile_opens_the_name_card_in_the_sidebar() {
    let plus = || Target::role("button").name("Make a bot");
    for (screen, popped) in SIDEBARS.map(|s| [(s, false), (s, true)]).concat() {
        let case = format!("sidebar {screen:?}, popped out {popped}");
        let mut world = started_sized(with_the_sessions_tile(popped), screen, (4000.0, 900.0));
        click(&mut world, "queue.desktop.1");
        world.settle();
        if popped {
            let window = world.tile_windows()[0].key.clone();
            world.tile_gesture(&window, |app| app.click(plus()));
            assert!(
                world
                    .tile_screen(&window)
                    .find(Target::key(FIELD))
                    .is_none()
            );
        } else {
            let its_own = world.screen().all(plus()).into_iter().find(in_the_tile);
            click(&mut world, &its_own.and_then(|node| node.key).expect(&case));
        }
        world.settle();
        world.gesture(|app| app.type_text("Rent"));
        assert_eq!(world.screen().all(Target::key(FIELD)).len(), 1, "{case}");
        assert_eq!(card(&world)["name"], "Rent", "{case}");
        press(&mut world, Key::Escape);
        assert!(!has(&world, FIELD), "{case}");
        let keyboard = world.screen().focused().expect(&case);
        assert_eq!(keyboard.name.as_deref(), Some("Make a bot"), "{case}");
        assert!(!in_the_tile(&keyboard), "{case}");
    }
}

/// How the bot's row reads, such as `unread, idle`.
fn reads(world: &World, name: &str) -> Option<String> {
    let screen = world.screen();
    let at = Target::role("list-item").name(format!("Open {name}"));
    screen.find(at)?.value
}

#[test]
fn a_bot_whose_agent_did_not_start_opens_on_why_and_its_row_waits_for_the_user_until_a_retry() {
    in_each_sidebar(bots, |world, place| {
        world.daemon.answer_in_turn("bot_new", [Answer::Hold]);
        press_the_plus(world);
        world.gesture(|app| app.type_text("Quill"));
        press(world, Key::Enter);
        let asked = world.daemon.sent_of("bot_new")[0].clone();
        world.daemon.reply_to(
            &asked,
            json!({ "event": "command_outcome", "outcome": "ok" }),
        );
        let mut waiting = bot_session("s-quill", "quill", "Quill", "waiting_input");
        waiting.turn_owed = Some(true);
        world.daemon.emit(SessionRegisteredMessage {
            session: waiting.clone(),
            ..SessionRegisteredMessage::new()
        });
        world.daemon.emit(BotsUpdatedMessage {
            profile_id: "work".into(),
            bots: vec![bot("quill", "Quill", "s-quill")],
            ..BotsUpdatedMessage::new()
        });
        world.settle();
        assert!(!has(world, FIELD) && !has(world, REFUSAL), "{place}");
        let shown = world.daemon.sent_of("desktop_show_session");
        assert_eq!(shown[0]["session_id"], "s-quill", "{place} opens its chat");
        let chat = bot_desktop("s-quill", "Quill", &[], 2);
        world.daemon.reply_to(&shown[0], arrangement(chat));
        world.settle();
        let why = "attn cannot read its key for agent tools: permission denied";
        let end = json!({"_tag": "end", "id": "end/start", "entry": 1, "outcome": "failed",
            "notStarted": true, "harness": "claude",
            "failure": super::chat_tile::failure("not_started", "The agent did not start.", why)});
        world.daemon.deliver(
            "wire-client/s-quill",
            1,
            true,
            &json!([{"_tag": "timeline", "timeline": {"conversation": "c1", "rows": [end], "state": {"status": "idle"}}}]),
        );
        world.settle();

        let part = |part: &str| format!("tile.p-bot.chat.failed.end/start.{part}");
        let named = |world: &World, name: &str| {
            let key = Target::key(part(name));
            world.screen().get(key).name.unwrap_or_default()
        };
        assert_eq!(named(world, "card"), "Quill did not start", "{place}");
        assert_eq!(named(world, "error"), why, "{place}");
        assert!(!has(world, "tile.p-bot.bot.empty"), "{place}");
        assert!(has(world, "tile.p-bot.bot.page"), "{place}");
        assert_eq!(
            middle(world, &part("card")),
            middle(world, "tile.p-bot"),
            "{place}: the only thing in the chat stands in its middle"
        );
        let keyboard = world.screen().focused().and_then(|node| node.key);
        assert_eq!(keyboard.as_deref(), Some("tile.p-bot.chat.composer"));
        let read = reads(world, "Quill").unwrap_or_default();
        assert!(read.ends_with("waiting_input"), "{place}: {read}");

        click(world, "tile.p-bot.chat.retry");
        press_chord(world, "mod+enter");
        let retried = sent(world, "chat_continue", &["session_id"]);
        let once = json!({ "session_id": "s-quill" });
        assert_eq!(retried, json!([once, once]), "{place}");
        let continued = json!({"_tag": "notice", "id": "continue/end/start", "entry": 2,
            "event": "continued"});
        world.daemon.deliver(
            "wire-client/s-quill",
            2,
            true,
            &json!([{"_tag": "timeline", "timeline": {"conversation": "c1", "rows": [end, continued], "state": {"status": "idle"}}}]),
        );
        world.settle();
        assert!(!has(world, "tile.p-bot.chat.retry"), "{place}");
        assert!(!has(world, &part("card")), "{place}");
        assert_eq!(named(world, "fold"), "Quill did not start", "{place}");
        let opening = |world: &World| has(world, "tile.p-bot.bot.write_instructions");
        let tells = Target::role("label").name("Tell Quill what it is for.");
        assert!(opening(world), "{place}: {}", world.screen());
        assert!(world.screen().find(tells).is_some(), "{place}");
        let [_, line, _, high] = world.screen().bounds(Target::key(part("fold"))).unwrap();
        let [_, empty, _, _] = world
            .screen()
            .bounds(Target::key("tile.p-bot.bot.empty"))
            .unwrap();
        assert!(
            line + high <= empty,
            "{place}: the line stands above the opening line"
        );
        click(world, &part("fold"));
        assert_eq!(
            world
                .screen()
                .get(Target::key(part("error")))
                .name
                .as_deref(),
            Some(why),
            "{place}"
        );
        assert!(opening(world), "{place}");
        let said = json!({"_tag": "user", "id": "u3", "entry": 3, "text": "Read my receipts"});
        world.daemon.deliver(
            "wire-client/s-quill",
            3,
            true,
            &json!([{"_tag": "timeline", "timeline": {"conversation": "c1", "rows": [end, continued, said], "state": {"status": "working", "since": 0}}}]),
        );
        world.settle();
        assert!(!opening(world) && has(world, &part("fold")), "{place}");
        waiting.state = "idle".into();
        waiting.turn_owed = Some(false);
        world.daemon.emit(SessionStateChangedMessage {
            session: waiting,
            ..SessionStateChangedMessage::new()
        });
        world.settle();
        let read = reads(world, "Quill").unwrap_or_default();
        assert!(read.ends_with("idle"), "{place}: {read}");
    });
}

/// How far from the left the middle of `key` is, in whole points.
fn middle(world: &World, key: &str) -> i32 {
    let [x, _, w, _] = (world.screen().bounds(Target::key(key)))
        .unwrap_or_else(|| panic!("{key} is not on the screen"));
    (x + w / 2.0).round() as i32
}

/// The names of the bots' rows top to bottom.
fn rows(world: &World) -> Vec<String> {
    (world
        .screen()
        .descendants(Target::key("sidebar.bots.list"))
        .into_iter())
    .filter(|node| node.role == "list-item")
    .filter_map(|node| node.name)
    .collect()
}

/// The bot's row the arrows are on.
fn at(world: &World) -> Option<String> {
    let screen = world.screen();
    screen.active_option().or_else(|| screen.focused())?.name
}

#[test]
fn bots_stand_in_attns_order_and_the_arrows_and_enter_open_one() {
    in_each_sidebar(bots, |world, place| {
        assert_eq!(
            rows(world),
            ["Open Scout", "Open Ledger", "Open Atlas"],
            "{place}"
        );
        press_the_plus(world);
        press(world, Key::Escape);
        press(world, Key::Tab);
        if place == "the Sessions module" {
            assert_eq!(at(world).as_deref(), Some("Bots"), "Tab goes to the list");
            press(world, Key::Down);
        }
        assert_eq!(at(world).as_deref(), Some("Open Scout"), "{place}");
        press(world, Key::Down);
        assert_eq!(at(world).as_deref(), Some("Open Ledger"), "{place}");
        press(world, Key::Down);
        press(world, Key::Up);
        assert_eq!(at(world).as_deref(), Some("Open Ledger"), "{place}");
        press(world, Key::Enter);
        let opened = sent(world, "desktop_show_session", &["session_id"]);
        assert_eq!(opened, json!([{ "session_id": "s-ledger" }]), "{place}");

        let mut moved = bots().bots.unwrap_or_default();
        moved.reverse();
        moved[0].last_line = Some("Rent is paid".into());
        world.daemon.emit(BotsUpdatedMessage {
            profile_id: "work".into(),
            bots: moved,
            ..BotsUpdatedMessage::new()
        });
        world.settle();
        assert_eq!(
            rows(world),
            ["Open Atlas", "Open Ledger", "Open Scout"],
            "{place}"
        );
    });
}

fn bots_and_a_seed() -> InitialStateMessage {
    let mut initial = bots();
    initial.seeds = Some(vec![mapped()]);
    initial.seeds_total = Some(1);
    initial
}

/// Ledger says `line`, in which each of `names` is where its words start, its kind and its id.
fn says(world: &mut World, line: &str, names: &[(i64, &str, &str)]) {
    let mut said = bots().bots.unwrap_or_default();
    let names = names.iter().map(|(at, kind, id)| BotLineMention {
        at: *at,
        kind: (*kind).into(),
        id: (*id).into(),
    });
    said[1] = Bot {
        description: Some("Tracks expenses".into()),
        last_line: (!line.is_empty()).then(|| line.to_owned()),
        last_line_mentions: Some(names.collect()),
        ..said[1].clone()
    };
    world.daemon.emit(BotsUpdatedMessage {
        profile_id: "work".into(),
        bots: said,
        ..BotsUpdatedMessage::new()
    });
    world.settle();
}

/// The marks in Ledger's line, left to right.
fn marks(world: &World) -> Vec<String> {
    let its_own = |node: &Node| {
        node.key
            .as_deref()
            .is_some_and(|key| key.ends_with(".state"))
    };
    (world.screen())
        .descendants(Target::role("list-item").name("Open Ledger"))
        .into_iter()
        .filter(|node| node.role == "image" && !its_own(node))
        .filter_map(|node| node.name)
        .collect()
}

#[test]
fn a_bots_line_marks_each_thing_it_names_with_the_state_it_has_now() {
    in_each_sidebar(bots_and_a_seed, |world, place| {
        resolves(world, vec![mapper()]);
        assert!(marks(world).is_empty(), "{place}");

        let line = "Blå 🦐: Al, map, Bo, Cy, Di";
        let at = |name: &str| line.find(name).unwrap() as i64;
        let named = [
            (at("Al"), "session", "s-scout"),
            (at("map"), "seed", SEED),
            (at("Bo"), "session", MAPPER),
            (at("Cy"), "bot", "atlas"),
            (at("Di"), "bot", "penny"),
        ];
        says(world, line, &named);
        let states = ["working", "harvested seed", "closed", "idle"];
        assert_eq!(marks(world), states, "{place}");
        assert_eq!(rows(world)[1], "Open Ledger", "{place}");

        world.daemon.emit(SessionStateChangedMessage {
            session: bot_session("s-scout", "scout", "Scout", "waiting_input"),
            ..SessionStateChangedMessage::new()
        });
        world.daemon.emit(GardenSeedsChangedMessage {
            profile_id: "work".into(),
            order: vec![SEED.into()],
            seeds: vec![Seed {
                status: "growing".into(),
                ..mapped()
            }],
            total: 1,
            ..GardenSeedsChangedMessage::new()
        });
        world.settle();
        let states = ["waiting input", "growing seed", "closed", "idle"];
        assert_eq!(marks(world), states, "{place}, once two of them moved");
        assert!(
            world.runtime_rests_for(std::time::Duration::from_secs(1)),
            "{place}"
        );

        says(world, line, &[(at("Al"), "seed", SEED)]);
        assert_eq!(marks(world), ["growing seed"], "{place}, same words");
    });
}

#[test]
fn a_place_that_is_none_in_the_bots_line_gets_no_mark() {
    in_each_sidebar(bots_and_a_seed, |world, place| {
        let places = [-1, 2, 6, 7, 4000];
        says(world, "På kö", &places.map(|at| (at, "seed", SEED)));
        assert_eq!(marks(world), Vec::<String>::new(), "{place}");
        says(world, "På kö", &[(4, "seed", SEED)]);
        assert_eq!(marks(world), ["harvested seed"], "{place}");
        says(world, "", &[(0, "seed", SEED)]);
        assert_eq!(marks(world), Vec::<String>::new(), "{place}, described");
    });
}

#[test]
fn a_bots_row_counts_the_asks_it_brought_and_waits_until_they_are_answered() {
    fn with_workers() -> InitialStateMessage {
        let mut initial = bots();
        let workers = ["ledger", "scout"].map(|of| Session {
            worker_of: Some(of.into()),
            hidden: Some(true),
            ..session(&format!("s-worker-of-{of}"), "waiting_input")
        });
        initial.sessions.as_mut().unwrap().extend(workers);
        initial
    }
    in_each_sidebar(with_workers, |world, place| {
        let shows = |world: &mut World, asks: Vec<Ask>| {
            world.daemon.emit(AsksUpdatedMessage {
                profile_id: "work".into(),
                asks,
                ..AsksUpdatedMessage::new()
            });
            world.settle();
            ["ledger", "scout"].map(|bot| {
                let state = said_by_row(world, bot, "state").unwrap();
                (state, said_by_row(world, bot, "ask"))
            })
        };
        let asked = |id: &str, by: &str| ask(id, by, "Which one?", 1, cache_store().parts);
        let passed = |id: &str, bot: &str| asked(id, &format!("s-worker-of-{bot}"));
        let its_own = asked("a-own", "s-ledger");
        let said = |state: &str, asks: Option<&str>| (state.to_owned(), asks.map(str::to_owned));

        assert_eq!(
            shows(
                world,
                vec![passed("a-1", "ledger"), its_own, passed("a-2", "scout")]
            ),
            [
                said("waiting input", Some("2 open asks")),
                said("working", Some("1 open ask"))
            ],
            "{place}"
        );
        assert_eq!(
            shows(world, vec![passed("a-1", "ledger")]),
            [
                said("waiting input", Some("1 open ask")),
                said("working", None)
            ],
            "{place}"
        );
        assert_eq!(
            shows(world, vec![]),
            [said("idle", None), said("working", None)],
            "{place}"
        );
    });
}

#[test]
fn a_bots_row_counts_the_ask_of_a_routine_that_the_app_hears_of_last() {
    fn asked_by_a_routine() -> InitialStateMessage {
        let mut initial = bots();
        let rent = routine_chat("s-rent", 7, "Rent check", "waiting_input");
        initial.sessions.as_mut().unwrap().push(rent);
        let asked = ask("a-1", "s-rent", "Which one?", 1, cache_store().parts);
        initial.asks = Some(vec![asked]);
        initial
    }
    in_each_sidebar(asked_by_a_routine, |world, place| {
        world.daemon.emit(AutomationStatesMessage {
            profile_id: "work".into(),
            automations: vec![AutomationState {
                id: 7,
                name: "Rent check".into(),
                enabled: true,
                bot: Some("ledger".into()),
                ..AutomationState::default()
            }],
            ..AutomationStatesMessage::new()
        });
        world.settle();
        let said = ["state", "ask"].map(|part| said_by_row(world, "ledger", part));
        let waits = ["waiting input", "1 open ask"].map(|words| Some(words.to_owned()));
        assert_eq!(said, waits, "{place}");
    });
}

#[test]
fn the_section_stands_with_no_bots_and_goes_with_the_setting() {
    fn none() -> InitialStateMessage {
        with_bots(one_desktop(vec![turn("a1", 5)]), true)
    }
    fn off() -> InitialStateMessage {
        with_bots(bots(), false)
    }
    in_each_sidebar(none, |world, place| {
        press_the_plus(world);
        assert_eq!(card(world)["keyboard"], true, "{place}");
        assert!(!has(world, "sidebar.bots.list"), "{place}");
    });
    in_each_sidebar(off, |world, place| {
        assert!(!has(world, "sidebar.bots.section"), "{place}");
    });
}
