use std::collections::{BTreeMap, BTreeSet};

use attn_protocol::{
    BotsUpdatedMessage, CrewMember, CrewUpdatedMessage, GardenSeedsUpdatedMessage,
    HarnessCatalogMessage, InitialStateMessage, ModuleScreen, ModuleSourceEvent, PR,
    PRsUpdatedMessage, ProfileID, Session, SessionsUpdatedMessage, SettingsUpdatedMessage,
    TilePoint, TileRequestMessage,
};
use attn_testkit::tree::{below, pane, row, tile};
use attn_testkit::{Daemon, Target, World, built_in_harnesses};
use serde_json::{Value, json};

use super::bots::{bot, with_bots};
use super::chat_tile::{COMPOSER, arranged, chat_session, emit, idle, start_with, timeline};
use super::module_screens::{in_a_window_beside_an_agent, says};
use super::module_sessions_home::waiting;
use super::module_shots::{ONE_TILE, arrange, unnoticed};
use super::queue::turn;
use super::sidebar::{self, session};

/// The screen the person uses.
const NEAR: &str = r#"
local ui = require("@rune/ui")
local presses = 0
return {
	render = function()
		return ui.col({}, {
			ui.button({ key = "near.add", label = "Add", onPress = function() presses += 1 end }),
			ui.text(`{presses} presses`, { key = "near.said" }),
		})
	end,
}
"#;

/// A screen whose one large button shows `PART`, which draws over the window or asks for the
/// keyboard.
pub(super) const FAR: &str = r#"
local ui = require("@rune/ui")
local open = false
local presses, picks, dismissals = 0, 0, 0
local function pick()
	picks += 1
	open = false
end
local function dismiss()
	dismissals += 1
	open = false
end
return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, {
			ui.col({ key = "far.opens", h = 200, role = "button", label = "Open", onPress = function()
				presses += 1
				open = true
			end }, {}),
			ui.text(`{presses} presses, {picks} picks, {dismissals} dismissals`, { key = "far.said" }),
			PART,
		})
	end,
}
"#;

/// What opens over the window from [`FAR`], and the part of it that takes the keyboard.
pub(super) const OVER_THE_WINDOW: [(&str, &str); 3] = [
    (
        r#"ui.menu({ key = "far.menu", anchor = "far.opens", open = open,
			items = { { key = "one", label = "One" }, { key = "two", label = "Two" } }, onPick = pick, onDismiss = dismiss })"#,
        "far.menu.one",
    ),
    (
        r#"ui.snoozeMenu({ key = "far.menu", anchor = "far.opens", open = open, name = "Ash",
			onPick = pick, onWait = pick, onDismiss = dismiss })"#,
        "far.menu.snooze.30m",
    ),
    (
        r#"ui.popover({ key = "far.menu", anchor = "far.opens", open = open, label = "Far", onDismiss = dismiss }, {
			ui.button({ key = "far.inside", label = "Inside", onPress = pick }),
		})"#,
        "far.inside",
    ),
];

/// A window that fits one column: the person's tile over an agent's terminal, and a tile that
/// draws [`FAR`] with `part` beyond the edge.
fn beside_the_view(part: &str) -> World {
    beside_the_view_of(FAR.replace("PART", part))
}

fn beside_the_view_of(far: String) -> World {
    let screen = |name: &str| ModuleScreen {
        name: name.into(),
        place: attn_protocol::ModulePlace::Tile,
        script: Some(format!("{name}.luau")),
        ..ModuleScreen::default()
    };
    let module = ModuleSourceEvent {
        module: "board".into(),
        title: "Board".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([
            ("far.luau".to_owned(), far),
            ("near.luau".to_owned(), NEAR.to_owned()),
        ]),
        screens: vec![screen("far"), screen("near")],
        ..ModuleSourceEvent::new()
    };
    let bots = [("chat_agents_enabled", "true"), ("bots_enabled", "true")];
    let mut world = in_a_window_beside_an_agent(module, &bots, ONE_TILE);
    go_to(&mut world, "near-tile");
    click_near(&mut world, 1);
    world
}

fn tiles() -> Value {
    let screen = |id: &str, screen: &str| {
        json!({"type": "tile", "tile_id": id, "tile_kind": "module",
            "tile_params": json!({"module": "board", "screen": screen}).to_string()})
    };
    row([
        below(screen("near-tile", "near"), pane("p0")),
        screen("module-tile", "far"),
    ])
}

/// The person moves the desktop to `tile`, which takes the other column out of view.
fn go_to(world: &mut World, tile: &str) {
    arrange(world, &tiles(), tile);
    let near = world.screen().find(Target::key("near.add")).is_some();
    assert_eq!(near, tile == "near-tile", "{}", world.screen());
}

fn click_near(world: &mut World, presses: usize) {
    world.gesture(|app| app.click(Target::key("near.add")));
    let said = format!("{presses} presses");
    assert_eq!(says(world, "near.said"), Some(said), "the click lands");
}

fn focus(world: &World) -> Option<String> {
    world.screen().focused().and_then(|node| node.key)
}

fn far_part(key: &str) -> Option<String> {
    Some(attn_tile::part_key("module-tile", key))
}

fn over_the_window(world: &World) -> bool {
    let screen = world.screen();
    OVER_THE_WINDOW
        .iter()
        .any(|(_, first)| screen.find(Target::key(*first)).is_some())
}

fn a_press() -> TileRequestMessage {
    TileRequestMessage {
        action: attn_protocol::TileAction::Press,
        desktop_id: "d1".into(),
        at: Some(TilePoint { x: 100.0, y: 100.0 }),
        ..TileRequestMessage::new()
    }
}

fn a_shot() -> TileRequestMessage {
    TileRequestMessage {
        action: attn_protocol::TileAction::Shot,
        desktop_id: "d1".into(),
        ..TileRequestMessage::new()
    }
}

/// The lines of what the window `shows` that it did not show `before`.
fn new_in(shows: &str, before: &str) -> String {
    let before: BTreeSet<&str> = before.lines().collect();
    let new: Vec<&str> = (shows.lines())
        .filter(|line| !before.contains(line))
        .collect();
    new.join("\n")
}

/// Answers an agent's `request` for the far tile, and holds that no frame until the answer, nor
/// the window at rest after it, shows the person anything of it.
fn unnoticed_in_any_frame(world: &mut World, id: &str, request: TileRequestMessage) {
    let answer = unnoticed(world, |world| {
        let before = world.screen().to_string();
        world.daemon.emit(TileRequestMessage {
            request_id: id.into(),
            tile_id: "module-tile".into(),
            ..request
        });
        let answered = |world: &World| {
            (world.daemon.sent_of("tile_result").into_iter()).find(|r| r["request_id"] == id)
        };
        for _ in 0..60 {
            world.next_frame();
            let shows = world.screen().to_string();
            assert!(
                shows == before,
                "a frame of {id}: {}",
                new_in(&shows, &before)
            );
            if answered(world).is_some() {
                break;
            }
        }
        world.settle();
        world.settle();
        answered(world).unwrap_or_else(|| panic!("the window never answered {id}"))
    });
    assert!(
        answer["success"] == true || answer["png"].is_string(),
        "{id}: {answer}"
    );
}

/// Asks for a shot of the terminal in view, which attn refuses at once while anything covers the
/// tiles and otherwise answers as the window paints.
fn assert_nothing_covers_the_tiles(world: &mut World) {
    let id = format!("terminal-{}", world.daemon.sent_of("tile_result").len());
    world.daemon.emit(TileRequestMessage {
        request_id: id.clone(),
        desktop_id: "d1".into(),
        tile_id: "p0".into(),
        ..a_shot()
    });
    world.settle();
    let refused =
        (world.daemon.sent_of("tile_result").into_iter()).find(|r| r["request_id"] == id.as_str());
    assert!(refused.is_none(), "{refused:?}");
}

#[test]
fn what_an_agent_opens_in_a_tile_out_of_view_never_meets_the_person_until_they_go_there() {
    for (part, first) in OVER_THE_WINDOW {
        let mut world = beside_the_view(part);
        let steps = [
            ("opens", a_press()),
            ("pictures", a_shot()),
            ("presses again", a_press()),
        ];
        for (n, (id, request)) in steps.into_iter().enumerate() {
            unnoticed_in_any_frame(&mut world, id, request);
            click_near(&mut world, n + 2);
            assert_nothing_covers_the_tiles(&mut world);
        }

        go_to(&mut world, "module-tile");
        assert_eq!(focus(&world), far_part(first), "it opens as usual");
        world.gesture(|app| app.click(Target::key(first)));
        assert!(!over_the_window(&world), "a click picks its first part");
        assert_eq!(
            says(&world, "far.said").as_deref(),
            Some("2 presses, 1 picks, 0 dismissals")
        );
    }
}

#[test]
fn a_screen_out_of_view_that_an_agent_tells_to_fill_the_window_fills_nothing_then_or_later() {
    let fills = FAR
        .replace("presses += 1", "attn.fillWindow(true)")
        .replace(
            "PART",
            r#"ui.text(if attn.fillsWindow() then "fills" else "in place", { key = "far.place" })"#,
        )
        .replacen('\n', "\nlocal attn = require(\"@attn/attn\")\n", 1);
    let mut world = beside_the_view_of(fills);
    unnoticed_in_any_frame(&mut world, "fills", a_press());
    click_near(&mut world, 2);
    go_to(&mut world, "module-tile");
    assert_eq!(says(&world, "far.place").as_deref(), Some("in place"));
}

#[test]
fn a_menu_goes_with_its_tile_out_of_view_and_is_back_with_the_keyboard_when_the_person_is() {
    for (part, first) in OVER_THE_WINDOW {
        let mut world = beside_the_view(part);
        go_to(&mut world, "module-tile");
        world.gesture(|app| app.click(Target::key("far.opens")));
        assert_eq!(focus(&world), far_part(first), "the person opened it");

        go_to(&mut world, "near-tile");
        assert!(!over_the_window(&world), "{}", world.screen());
        click_near(&mut world, 2);
        for key in ["down", "enter", "escape"] {
            world.gesture(|app| app.press(key));
        }
        assert_nothing_covers_the_tiles(&mut world);

        go_to(&mut world, "module-tile");
        assert_eq!(focus(&world), far_part(first), "it is back as it was");
        world.gesture(|app| app.press("escape"));
        assert_eq!(
            says(&world, "far.said").as_deref(),
            Some("1 presses, 0 picks, 1 dismissals"),
            "the keys pressed elsewhere never reached it"
        );
    }
}

#[test]
fn a_name_card_an_agent_opens_in_a_tile_out_of_view_takes_the_keyboard_once_the_person_goes_there()
{
    let mut world = beside_the_view(
        r#"open and ui.nameCard({ key = "far.card", placeholder = "Name", action = "Make", onSubmit = pick, onCancel = dismiss })"#,
    );
    unnoticed_in_any_frame(&mut world, "opens", a_press());
    unnoticed_in_any_frame(&mut world, "pictures", a_shot());

    go_to(&mut world, "module-tile");
    assert_eq!(focus(&world), far_part("far.card.name"));
}

/// A screen that draws the row of an agent whose mark opens attn's own card.
const AN_AGENTS_ROW: &str = r#"
local ui = require("@rune/ui")
return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, {
			ui.agentRow({ key = "far.row", id = "a2", name = "Ash", harness = "claude", state = "working",
				chain = { label = "Chain", mark = { icon = "role-chain" } } }),
		})
	end,
}
"#;

#[test]
fn an_agents_press_and_hover_on_a_row_out_of_view_leave_the_card_the_person_opened() {
    let mut world = beside_the_view_of(AN_AGENTS_ROW.into());
    world.daemon.emit(SessionsUpdatedMessage {
        sessions: Some(vec![
            session("a1", "working"),
            Session {
                dispatcher_session_id: Some(attn_protocol::SessionID::new("a1")),
                ..session("a2", "working")
            },
        ]),
        ..SessionsUpdatedMessage::new()
    });
    world.settle();

    go_to(&mut world, "module-tile");
    let bounds = |world: &World, key: &str| {
        (world.screen().bounds(Target::key(key))).unwrap_or_else(|| panic!("{}", world.screen()))
    };
    let [left, top, _, _] = bounds(&world, "module.module-tile.body");
    let [x, y, w, h] = bounds(&world, "far.row.chain");
    let on_the_mark = Some(TilePoint {
        x: f64::from(x + w / 2.0 - left),
        y: f64::from(y + h / 2.0 - top),
    });
    let press = TileRequestMessage {
        at: on_the_mark.clone(),
        ..a_press()
    };
    let hover = TileRequestMessage {
        at: None,
        hover: on_the_mark,
        ..a_press()
    };
    world.gesture(|app| app.click(Target::key("far.row.chain")));
    let far_card = "far.row.chain.popover";
    assert!(world.screen().find(Target::key(far_card)).is_some());
    world.gesture(|app| app.press("escape"));

    go_to(&mut world, "near-tile");
    click_near(&mut world, 2);
    let card = "tile.p0.role.popover";
    let [x, y, w, h] = bounds(&world, "tile.p0.role");
    world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
    assert!(
        world.screen().find(Target::key(card)).is_some(),
        "the person's hover opens the card: {}",
        world.screen()
    );
    unnoticed_in_any_frame(&mut world, "hovers under a hovered card", hover.clone());
    unnoticed_in_any_frame(&mut world, "presses under a hovered card", press.clone());

    world.gesture(|app| app.click(Target::key("tile.p0.role")));
    assert_eq!(focus(&world).as_deref(), Some(card), "a click pins it");
    unnoticed_in_any_frame(&mut world, "hovers under a pinned card", hover);
    unnoticed_in_any_frame(&mut world, "presses under a pinned card", press);
}

/// A screen that draws the title bar's `PART`, which attn opens something of its own for.
const A_BAR_PART: &str = r#"
local ui = require("@rune/ui")
return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, { ui.row({}, { PART }) })
	end,
}
"#;

#[test]
fn an_agents_press_and_hover_on_a_bar_part_out_of_view_leave_the_list_the_person_opened() {
    for part in [
        r#"ui.waitingPill({ key = "far.part", waiting = 1 })"#,
        r#"ui.runsChip({ key = "far.part", runs = 1, needing = 1 })"#,
        r#"ui.criticalNotice({ key = "far.part", count = 1 })"#,
    ] {
        let mut world = beside_the_view_of(A_BAR_PART.replace("PART", part));
        world.daemon.emit(SettingsUpdatedMessage {
            settings: Some(BTreeMap::from(
                ["queue_mode_enabled"].map(|on| (on.into(), "true".into())),
            )),
            ..SettingsUpdatedMessage::new()
        });
        world.settle();
        world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));

        go_to(&mut world, "module-tile");
        let bounds = |world: &World, key: &str| {
            (world.screen().bounds(Target::key(key)))
                .unwrap_or_else(|| panic!("{}", world.screen()))
        };
        let [left, top, _, _] = bounds(&world, "module.module-tile.body");
        let [x, y, w, h] = bounds(&world, "far.part");
        let on_the_part = Some(TilePoint {
            x: f64::from(x + w / 2.0 - left),
            y: f64::from(y + h / 2.0 - top),
        });
        let press = TileRequestMessage {
            at: on_the_part.clone(),
            ..a_press()
        };
        let hover = TileRequestMessage {
            at: None,
            hover: on_the_part,
            ..a_press()
        };

        go_to(&mut world, "near-tile");
        let [x, y, w, h] = bounds(&world, "queue-bar.pill");
        world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
        let open = |world: &World| world.screen().find(Target::key("queue-bar.peek")).is_some();
        assert!(open(&world), "the person's hover opens attn's list");
        unnoticed_in_any_frame(&mut world, "hovers", hover);
        unnoticed_in_any_frame(&mut world, "presses", press);
        assert!(open(&world), "{part}");
    }
}

#[test]
fn a_hover_on_a_bar_part_in_a_tile_opens_no_list() {
    let part = r#"ui.waitingPill({ key = "far.part", waiting = 1 })"#;
    let mut world = beside_the_view_of(A_BAR_PART.replace("PART", part));
    go_to(&mut world, "module-tile");
    let [x, y, w, h] = (world.screen().bounds(Target::key("far.part"))).expect("the pill is drawn");
    world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
    assert!(world.screen().find(Target::key("queue-bar.peek")).is_none());
    world.gesture(|app| app.click(Target::key("far.part")));
    assert!(world.screen().find(Target::key("palette.dialog")).is_some());
}

/// A screen whose one large button runs attn's command `COMMAND` and says what came of it.
pub(super) const ASKS_ATTN: &str = r#"
local attn = require("@attn/attn")
local ui = require("@rune/ui")
local said = "-"
return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, {
			ui.col({ key = "far.opens", h = 200, role = "button", label = "Open", onPress = function()
				local came = attn.run(COMMAND)
				said = `{came.outcome}: {came.reason or "-"}`
			end }, {}),
			ui.text(said, { key = "far.said" }),
		})
	end,
}
"#;

pub(super) fn a_pull_request() -> PRsUpdatedMessage {
    PRsUpdatedMessage {
        prs: Some(vec![PR {
            id: "pr-1".into(),
            repo: "acme/web".into(),
            number: 42,
            title: "Ship it".into(),
            host: "github.com".into(),
            role: attn_protocol::PRRole::Author,
            ..PR::default()
        }]),
        ..PRsUpdatedMessage::new()
    }
}

pub(super) fn a_crew_member() -> CrewUpdatedMessage {
    CrewUpdatedMessage {
        members: vec![CrewMember {
            id: "scout".into(),
            name: "Scout".into(),
            profile_id: ProfileID::new("work"),
            ..CrewMember::default()
        }],
        ..CrewUpdatedMessage::new()
    }
}

const OUT_OF_VIEW: &str = "refused: The person does not see this screen, so it cannot open or move anything in their window. Ask them to go to it.";

#[test]
fn a_command_that_confirms_is_refused_out_of_view_and_asks_the_person_who_sees_its_tile() {
    for command in [
        r#""dialog.open", { title = "Go on?" }"#,
        r#""pr.approve", { id = "pr-1" }"#,
        r#""pr.merge", { id = "pr-1" }"#,
        r#""seed.cancelWait", { id = "s-later" }"#,
        r#""bot.remove", { bot = "ledger" }"#,
    ] {
        let mut world = beside_the_view_of(ASKS_ATTN.replace("COMMAND", command));
        world.daemon.emit(a_pull_request());
        world.daemon.emit(GardenSeedsUpdatedMessage {
            profile_id: ProfileID::new("work"),
            total: 1,
            seeds: vec![waiting("s-later", "Ship", "Land", 240)],
            ..GardenSeedsUpdatedMessage::new()
        });
        world.daemon.emit(BotsUpdatedMessage {
            profile_id: ProfileID::new("work"),
            bots: vec![bot("ledger", "Ledger", "chat-1")],
            ..BotsUpdatedMessage::new()
        });
        world.settle();
        unnoticed_in_any_frame(&mut world, "asks", a_press());

        go_to(&mut world, "module-tile");
        assert_eq!(
            says(&world, "far.said").as_deref(),
            Some(OUT_OF_VIEW),
            "{command}"
        );
        world.gesture(|app| app.click(Target::key("far.opens")));
        world.settle();
        let asks = world.screen().find(Target::role("dialog")).is_some();
        assert!(asks, "{command}: {}", world.screen());
    }
}

/// An agent on no desktop.
const ELSEWHERE: &str = "elsewhere";

/// A chat that the person writes in under a folded tile whose button runs attn's `command`.
fn over_a_chat(command: &str) -> World {
    let chat = Session {
        kind: attn_protocol::SessionKind::Chat,
        ..chat_session(None)
    };
    let mut world = start_with(Daemon::scripted(), chat, |state| {
        let mut state = with_bots(state, true);
        let sessions = state.sessions.as_mut().expect("the chat");
        sessions.push(session(ELSEWHERE, "working"));
        sessions.push(turn("next", 30));
        state
    });
    world.open_desktop();
    let mut settings = with_bots(InitialStateMessage::new(), true).settings;
    (settings.as_mut().expect("the settings with bots on"))
        .insert("queue_mode_enabled".into(), "true".into());
    world.daemon.emit(SettingsUpdatedMessage {
        settings,
        ..SettingsUpdatedMessage::new()
    });
    world.daemon.emit(HarnessCatalogMessage {
        harnesses: built_in_harnesses(),
        ..HarnessCatalogMessage::new()
    });
    world.daemon.emit(a_pull_request());
    world.daemon.emit(a_crew_member());
    world.daemon.emit(GardenSeedsUpdatedMessage {
        profile_id: ProfileID::new("work"),
        total: 1,
        seeds: vec![waiting("s-later", "Ship", "Land", 240)],
        ..GardenSeedsUpdatedMessage::new()
    });
    world.daemon.emit(BotsUpdatedMessage {
        profile_id: ProfileID::new("work"),
        bots: vec![bot("ledger", "Ledger", ELSEWHERE)],
        ..BotsUpdatedMessage::new()
    });
    world.daemon.emit(ModuleSourceEvent {
        module: "board".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("far.luau".to_owned(), ASKS_ATTN.replace("COMMAND", command))]),
        screens: vec![ModuleScreen {
            name: "far".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("far.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    unfold(&mut world, "c", 2);
    emit(&mut world, 1, true, timeline(json!([]), idle()));
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world
}

fn unfold(world: &mut World, active: &str, revision: i64) {
    arrange_far(world, true, active, revision);
}

fn arrange_far(world: &mut World, folds: bool, active: &str, revision: i64) {
    let params = json!({"module": "board", "screen": "far"}).to_string();
    let far = json!({"type": "tile", "tile_id": "module-tile", "tile_kind": "module", "tile_params": params});
    let mut stack = below(far, pane("c"));
    stack["children"][0]["accordion"] = folds.into();
    let mut arranged = arranged(stack, revision);
    arranged.desktops[0].active_pane_id = active.into();
    let mut other = arranged.desktops[0].clone();
    other.id = OTHER_DESKTOP.into();
    other.name = "Desktop 2".into();
    other.order_key = "2".into();
    other.shortcut_slot = Some(2);
    other.tree_json = pane("n").to_string();
    other.active_pane_id = "n".into();
    other.panes = vec![sidebar::pane(OTHER_DESKTOP, "n", "next")];
    arranged.desktops.push(other);
    world.daemon.emit(arranged);
    world.settle();
}

/// Where the next agent that owes the person a turn is.
const OTHER_DESKTOP: &str = "work/desktop_2";

fn a_press_over_the_chat() -> TileRequestMessage {
    TileRequestMessage {
        desktop_id: "work/desktop_1".into(),
        ..a_press()
    }
}

fn shown_agents(world: &World) -> Vec<Value> {
    (world.daemon.sent_of("desktop_show_session").into_iter())
        .map(|sent| sent["session_id"].clone())
        .collect()
}

#[test]
fn a_command_that_opens_or_moves_something_is_refused_out_of_view() {
    for (command, sends) in [
        (
            r#""desktop.goTo", { id = "work/desktop_2" }"#,
            Some("desktop_set_current"),
        ),
        (
            r#""agent.open", { id = "elsewhere" }"#,
            Some("desktop_show_session"),
        ),
        (
            r#""module.showScreen", { screen = "far", subject = { item = "one" } }"#,
            Some("desktop_dock_tile"),
        ),
        (
            r#""link.open", { url = "https://example.test/", where = "system" }"#,
            None,
        ),
    ] {
        let mut world = over_a_chat(command);
        let opened = |world: &mut World| match sends {
            Some(cmd) => world.daemon.sent_of(cmd).len(),
            None => world.opened_links().len(),
        };
        let before = opened(&mut world);
        unnoticed_in_any_frame(&mut world, "opens", a_press_over_the_chat());
        assert_eq!(opened(&mut world), before, "{command}");

        unfold(&mut world, "module-tile", 3);
        assert_eq!(
            says(&world, "far.said").as_deref(),
            Some(OUT_OF_VIEW),
            "{command}"
        );
        world.gesture(|app| app.click(Target::key("far.opens")));
        world.settle();
        assert_eq!(opened(&mut world), before + 1, "{command}");
    }
}

#[test]
fn a_command_that_changes_attn_does_so_out_of_view_and_opens_nothing() {
    for (command, sends, opens) in [
        (r#""crew.start", { member = "scout" }"#, "crew_start", true),
        (r#""bot.new", { name = "Ledger" }"#, "bot_new", true),
        (
            r#""seed.resumeHere", { id = "s-later" }"#,
            "seed_resume",
            true,
        ),
        (
            r#""session.close", { id = "sess-chat" }"#,
            "unregister",
            false,
        ),
        (
            r#""session.rename", { id = "sess-chat", name = "Atlas" }"#,
            "rename_session",
            false,
        ),
        (
            r#""chat.model", { id = "sess-chat", model = "claude-sonnet-4-6", anchor = "far.opens" }"#,
            "chat_model",
            false,
        ),
    ] {
        let mut world = over_a_chat(command);
        for (cmd, event) in [
            ("crew_start", "crew_start_result"),
            ("seed_resume", "seed_resume_result"),
        ] {
            world.daemon.on(cmd, move |request| {
                vec![json!({"event": event, "request_id": request["request_id"],
                    "success": true, "session_id": ELSEWHERE})]
            });
        }
        world.daemon.on("bot_new", |request| {
            vec![json!({"event": "command_outcome", "request_id": request["request_id"], "outcome": "ok"})]
        });
        unnoticed_in_any_frame(&mut world, "changes", a_press_over_the_chat());
        assert_eq!(world.daemon.sent_of(sends).len(), 1, "{command}");
        assert_eq!(shown_agents(&world), [json!(null); 0], "{command}");
        if sends == "crew_start" {
            let sent = &world.daemon.sent_of(sends)[0];
            assert_eq!(
                sent["no_focus"], true,
                "the home shows the member it starts"
            );
        }

        if opens {
            unfold(&mut world, "module-tile", 3);
            assert_eq!(
                says(&world, "far.said").as_deref(),
                Some("ok: -"),
                "{command}"
            );
            world.gesture(|app| app.click(Target::key("far.opens")));
            world.settle();
            assert_eq!(world.daemon.sent_of(sends).len(), 2, "{command}");
            assert_eq!(shown_agents(&world), [ELSEWHERE], "{command}");
        }
    }
}

/// The agents of [`over_a_chat`], where the chat the person reads owes them a turn or no longer does.
fn the_chats_turn(world: &mut World, owed: bool) {
    let chat = Session {
        kind: attn_protocol::SessionKind::Chat,
        state: attn_protocol::SessionState::WaitingInput,
        turn_owed: owed.then_some(true),
        turn_opened_at: turn("chat", 60).turn_opened_at,
        ..chat_session(None)
    };
    world.daemon.emit(SessionsUpdatedMessage {
        sessions: Some(vec![chat, session(ELSEWHERE, "working"), turn("next", 30)]),
        ..SessionsUpdatedMessage::new()
    });
    world.settle();
}

const ENDS_THE_CHATS_TURN: [(&str, &str); 3] = [
    (r#""session.settle", { id = "sess-chat" }"#, "settle_turn"),
    (
        r#""session.snooze", { id = "sess-chat", ["until"] = "1h" }"#,
        "snooze_turn",
    ),
    (
        r#""session.wait", { id = "sess-chat", ["until"] = "1h" }"#,
        "wait_session",
    ),
];

#[test]
fn a_turn_that_a_press_out_of_view_ends_leaves_the_window_on_its_agent() {
    for (command, sends) in ENDS_THE_CHATS_TURN {
        let mut world = over_a_chat(command);
        the_chats_turn(&mut world, true);
        unnoticed_in_any_frame(&mut world, "ends", a_press_over_the_chat());
        assert_eq!(world.daemon.sent_of(sends).len(), 1, "{command}");
        the_chats_turn(&mut world, false);
        assert_eq!(shown_agents(&world), [json!(null); 0], "{command}");

        the_chats_turn(&mut world, true);
        arrange_far(&mut world, false, "c", 3);
        world.gesture(|app| app.click(Target::key("far.opens")));
        world.settle();
        assert_eq!(world.daemon.sent_of(sends).len(), 2, "{command}");
        the_chats_turn(&mut world, false);
        assert_eq!(shown_agents(&world), ["next"], "{command}, in view");
    }
}

#[test]
fn the_window_moves_on_when_the_person_ends_a_turn_that_a_press_out_of_view_was_to_end() {
    let [_, _, (wait, _)] = ENDS_THE_CHATS_TURN;
    for presses in [
        &["queue-turn.sess-chat.settle"][..],
        &["queue-turn.sess-chat.snooze", "snooze.menu.snooze.30m"],
    ] {
        let mut world = over_a_chat(wait);
        the_chats_turn(&mut world, true);
        unnoticed_in_any_frame(&mut world, "ends", a_press_over_the_chat());
        for &key in presses {
            world.gesture(|app| app.click(Target::key(key)));
        }
        the_chats_turn(&mut world, false);
        assert_eq!(shown_agents(&world), ["next"], "{presses:?}");
    }
}

#[test]
fn a_bots_name_the_person_types_outlives_what_an_agent_presses_out_of_view() {
    for command in [r#""bot.cancel", {}"#, r#""bot.new", { name = "Ledger" }"#] {
        let mut world = over_a_chat(command);
        world.gesture(|app| app.click(Target::role("button").name("Make a bot")));
        world.gesture(|app| app.type_text("Atlas"));
        unnoticed_in_any_frame(&mut world, "presses", a_press_over_the_chat());
    }
}

#[test]
fn a_command_that_opens_attns_menu_is_refused_out_of_view() {
    for (command, menu) in [
        (r#""ui.openSettings""#, "settings.nav.general"),
        (
            r#""pr.chooseHarness", { id = "pr-1", anchor = "far.opens" }"#,
            "harness-menu.claude",
        ),
        (r#""pr.newSession", { id = "pr-1" }"#, "harness-menu.claude"),
        (
            r#""chat.model", { id = "sess-chat", anchor = "far.opens" }"#,
            "settings.route-picker",
        ),
        (
            r#""chat.model", { id = "sess-chat" }"#,
            "settings.route-picker",
        ),
        (
            r#""session.rename", { id = "sess-chat" }"#,
            "session.rename.field",
        ),
        (
            r#""session.snooze", { id = "sess-chat" }"#,
            "snooze.menu.snooze.30m",
        ),
        (
            r#""desktop.moveTo", { id = "sess-chat" }"#,
            "palette.dialog",
        ),
        (
            r#""crew.details", { member = "scout" }"#,
            "crew.roster.scout",
        ),
    ] {
        let mut world = over_a_chat(command);
        unnoticed_in_any_frame(&mut world, "opens", a_press_over_the_chat());
        assert_eq!(focus(&world).as_deref(), Some(COMPOSER), "{command}");

        unfold(&mut world, "module-tile", 3);
        assert_eq!(
            says(&world, "far.said").as_deref(),
            Some(OUT_OF_VIEW),
            "{command}"
        );
        world.gesture(|app| app.click(Target::key("far.opens")));
        world.settle();
        let bounds = world.screen().bounds(Target::key(menu));
        assert!(
            bounds.is_some_and(|[_, _, w, h]| w > 0.0 && h > 0.0),
            "{command}: {bounds:?}"
        );
    }
}

#[test]
fn a_menu_of_a_card_goes_with_its_chat_out_of_view_and_stays_out_of_an_agents_picture_of_it() {
    let stack = || {
        let mut stack = below(tile("m1", "machines"), pane("c"));
        stack["children"][0]["accordion"] = true.into();
        stack
    };
    let mut world = start_with(Daemon::scripted(), chat_session(None), |state| {
        with_bots(state, false)
    });
    world.open_desktop();
    world.daemon.emit(ModuleSourceEvent {
        module: "notes".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([(
            "card.luau".to_owned(),
            FAR.replace("PART", OVER_THE_WINDOW[0].0),
        )]),
        screens: vec![ModuleScreen {
            name: "card".into(),
            place: attn_protocol::ModulePlace::Chat,
            script: Some("card.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    let card = json!([{"_tag": "card", "id": "card/k1", "entry": 1, "module": "notes", "screen": "card", "text": "A card"}]);
    emit(&mut world, 1, true, timeline(card, idle()));
    let go_to = |world: &mut World, tile: &str, revision: i64| {
        let mut arranged = arranged(stack(), revision);
        arranged.desktops[0].active_pane_id = tile.into();
        world.daemon.emit(arranged);
        world.settle();
    };
    go_to(&mut world, "c", 2);
    world.gesture(|app| app.click(Target::key("far.opens")));
    assert!(over_the_window(&world), "{}", world.screen());

    go_to(&mut world, "m1", 3);
    assert!(!over_the_window(&world), "{}", world.screen());
    world.daemon.emit(TileRequestMessage {
        request_id: "chat".into(),
        desktop_id: "work/desktop_1".into(),
        tile_id: "c".into(),
        ..a_shot()
    });
    world.settle();
    world.present();
    let answer = world.daemon.sent_of("tile_result").remove(0);
    assert!(answer["png"].is_string(), "{answer}");
    assert!(!over_the_window(&world), "{}", world.screen());

    go_to(&mut world, "c", 4);
    assert!(over_the_window(&world), "it is back with its chat");
}
