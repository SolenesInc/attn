use std::sync::{Arc, Mutex};

use attn_protocol::{
    Bot, BotVersion, BotVersionsMessage, BotsUpdatedMessage, InitialStateMessage, Profile,
    ProfileID, SettingsUpdatedMessage,
};
use attn_testkit::{Daemon, Target, World, message};
use serde_json::{Value, json};

use super::bots::{arrangement, bot, bot_desktop, bot_session, the_bots_module, with_bots};

const FIRST: &str =
    "Track my subscriptions.\n- Keep one list.\n- Warn 3 days before.\n- Ask first.";
const SECOND: &str =
    "Track my subscriptions.\n- Keep one list.\n- Warn 7 days before.\n- Ask first.";

fn version(what: &str, version: i64, title: &str, text: &str, restored: Option<i64>) -> BotVersion {
    BotVersion {
        what: attn_protocol::BotText::from_wire(what),
        version,
        title: title.into(),
        text: text.into(),
        restored_from: restored,
        saved_at: "2026-12-22T09:00:00Z".into(),
    }
}

fn ledger(instructions: i64, description: i64) -> Bot {
    Bot {
        instructions: FIRST.into(),
        instructions_version: instructions,
        description_version: description,
        skills_version: 0,
        memory_version: 0,
        ..bot("ledger", "Ledger", "s-ledger")
    }
}

fn change(id: &str, what: &str, version: i64, text: &str) -> Value {
    json!({"_tag": "card", "id": id, "entry": version, "module": "bots", "screen": "change",
           "subject": {"bot": "ledger", "what": what, "version": version}, "text": text})
}

fn open_chat(shown: Bot, cards: Value) -> World {
    let initial = with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/desktop_1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![bot_desktop("s-ledger", "Ledger", &[], 1)]),
            sessions: Some(vec![bot_session("s-ledger", "ledger", "Ledger", "idle")]),
            bots: Some(vec![shown]),
            ..InitialStateMessage::new()
        },
        true,
    );
    let mut world = World::start_sized(Daemon::scripted().state(initial), (1600.0, 900.0));
    world.daemon.emit(the_bots_module());
    world.open_desktop();
    world.daemon.deliver(
        "wire-client/s-ledger",
        1,
        true,
        &json!([{"_tag": "timeline", "timeline": {"conversation": "c1", "rows": cards, "state": {}}}]),
    );
    world.settle();
    world
}

fn versions(world: &mut World, versions: Vec<BotVersion>) {
    world.daemon.emit(BotVersionsMessage {
        bot: "ledger".into(),
        versions,
        ..BotVersionsMessage::new()
    });
    world.settle();
}

fn said(world: &World) -> Vec<String> {
    (world
        .screen()
        .descendants(Target::key("tile.p-bot"))
        .into_iter())
    .filter_map(|node| node.name.or(node.value))
    .collect()
}

fn says(world: &World, words: &str) -> bool {
    said(world)
        .iter()
        .flat_map(|text| text.lines())
        .any(|line| line == words)
}

fn count(world: &World, words: &str) -> usize {
    (world.screen().descendants(Target::key("tile.p-bot")).iter())
        .filter(|node| {
            matches!(node.role.as_str(), "button" | "img" | "image")
                && node.name.as_deref() == Some(words)
        })
        .count()
}

fn marks(world: &World) -> (usize, usize) {
    (count(world, "Applied"), count(world, "Reverted"))
}

fn asked(world: &World) -> usize {
    world.daemon.sent_of("bot_versions_get").len()
}

#[test]
fn the_newest_change_card_reverts_with_its_changed_lines_an_older_one_offers_only_the_page_and_a_dropped_one_shows_its_text()
 {
    let cards = json!([
        change("card/k0", "instructions", 1, "Wrote instructions"),
        change("card/k1", "instructions", 3, "Updated instructions"),
        change("card/k2", "instructions", 4, "Updated instructions"),
    ]);
    let mut world = open_chat(ledger(4, 0), cards);
    world.settle_until("the app asks for the bot's versions", |world| {
        asked(world) == 1
    });
    assert_eq!(world.daemon.sent_of("bot_versions_get")[0]["bot"], "ledger");
    assert!(
        says(&world, "Updated instructions") && count(&world, "Revert") == 0,
        "before the versions arrive each card shows its text line"
    );

    versions(
        &mut world,
        vec![
            version("instructions", 4, "Updated instructions", SECOND, None),
            version("instructions", 3, "Updated instructions", FIRST, None),
            version("instructions", 2, "Updated instructions", "Track.", None),
        ],
    );
    world.settle_until("the kept changes draw", |world| marks(world) == (1, 0));
    assert!(
        says(&world, "Wrote instructions"),
        "a change whose version is no longer kept shows its text line"
    );
    assert_eq!(count(&world, "Revert"), 1, "only the newest change reverts");
    assert_eq!(count(&world, "Open instructions"), 2);
    for line in [
        "− - Warn 3 days before.",
        "+ - Warn 7 days before.",
        "  - Keep one list.",
        "  - Ask first.",
    ] {
        assert!(says(&world, line), "no line {line:?} in {:?}", said(&world));
    }

    world.daemon.on("bot_revert", |request| {
        vec![
            message(BotsUpdatedMessage {
                profile_id: ProfileID::new("work"),
                bots: vec![ledger(5, 0)],
                ..BotsUpdatedMessage::new()
            }),
            json!({"event": "command_outcome", "request_id": request["request_id"], "outcome": "ok"}),
        ]
    });
    world.gesture(|app| app.click(Target::role("button").name("Revert")));
    world.settle_until("the app reads the versions after the revert", |world| {
        asked(world) == 2
    });
    let reverts = world.daemon.sent_of("bot_revert");
    assert_eq!(reverts.len(), 1);
    assert_eq!(
        (
            &reverts[0]["bot"],
            &reverts[0]["what"],
            &reverts[0]["version"]
        ),
        (&json!("ledger"), &json!("instructions"), &json!(4))
    );
    versions(
        &mut world,
        vec![
            version("instructions", 5, "Reverted instructions", FIRST, Some(3)),
            version("instructions", 4, "Updated instructions", SECOND, None),
            version("instructions", 3, "Updated instructions", FIRST, None),
            version("instructions", 2, "Updated instructions", "Track.", None),
        ],
    );
    world.settle_until("the reverted card shows its mark", |world| {
        marks(world) == (0, 1)
    });
    assert_eq!(
        count(&world, "Revert"),
        0,
        "a reverted card offers no Revert"
    );
    assert_eq!(
        count(&world, "Open instructions"),
        1,
        "only the change that was not reverted offers the page"
    );
}

#[test]
fn a_refused_revert_says_why_on_its_card_and_a_first_version_shows_every_line_as_added() {
    let cards = json!([change("card/k1", "instructions", 1, "Wrote instructions")]);
    let mut world = open_chat(ledger(1, 0), cards);
    versions(
        &mut world,
        vec![version(
            "instructions",
            1,
            "Wrote instructions",
            FIRST,
            None,
        )],
    );
    world.settle_until("the first change draws", |world| marks(world) == (1, 0));
    let screen = world.screen();
    let column = screen
        .bounds(Target::key("tile.p-bot.chat.composer.card"))
        .expect("the composer draws");
    let card = screen
        .bounds(Target::key("tile.s-ledger/card/k1.render"))
        .expect("the change draws");
    let (left, right) = (
        card[0] - column[0],
        column[0] + column[2] - card[0] - card[2],
    );
    assert!(
        (left - right).abs() < 1.0 && (0.0..16.0).contains(&left),
        "the card {card:?} fills the conversation's column {column:?}"
    );
    for line in FIRST.lines() {
        assert!(says(&world, &format!("+ {line}")), "{line:?} is not added");
    }

    world.daemon.on("bot_revert", |request| {
        json!({"event": "command_outcome", "request_id": request["request_id"], "outcome": "refused",
               "reason": "version 1 is not the newest version of the instructions of Ledger"})
    });
    world.gesture(|app| app.click(Target::role("button").name("Revert")));
    world.settle_until("the card says why", |world| {
        says(
            world,
            "version 1 is not the newest version of the instructions of Ledger",
        )
    });
}

#[test]
fn a_change_card_draws_its_lines_again_after_bots_are_turned_off_and_on() {
    let cards = json!([change("card/k1", "instructions", 1, "Wrote instructions")]);
    let mut world = open_chat(ledger(1, 0), cards);
    let kept = || {
        vec![version(
            "instructions",
            1,
            "Wrote instructions",
            FIRST,
            None,
        )]
    };
    versions(&mut world, kept());
    world.settle_until("the change draws", |world| marks(world) == (1, 0));

    for on in [false, true] {
        world.daemon.emit(SettingsUpdatedMessage {
            settings: with_bots(InitialStateMessage::new(), on).settings,
            ..SettingsUpdatedMessage::new()
        });
        world.daemon.emit(BotsUpdatedMessage {
            profile_id: ProfileID::new("work"),
            bots: on.then(|| ledger(1, 0)).into_iter().collect(),
            ..BotsUpdatedMessage::new()
        });
        world.settle();
    }
    world.settle_until("the app asks for the versions again", |world| {
        asked(world) == 2
    });
    versions(&mut world, kept());
    world.settle_until("the change draws again", |world| marks(world) == (1, 0));
}

#[test]
fn a_change_card_opens_the_bots_page_on_the_tab_of_its_text_also_when_the_page_is_open() {
    let cards = json!([
        change("card/k1", "instructions", 1, "Wrote instructions"),
        change("card/k2", "description", 1, "Set description"),
    ]);
    let mut world = open_chat(ledger(1, 1), cards);
    versions(
        &mut world,
        vec![
            version("instructions", 1, "Wrote instructions", FIRST, None),
            version(
                "description",
                1,
                "Set description",
                "Tracks subscriptions",
                None,
            ),
        ],
    );
    let tiles: Arc<Mutex<Vec<Value>>> = Arc::default();
    world.daemon.on("desktop_dock_tile", move |request| {
        let mut tiles = tiles.lock().unwrap();
        tiles.push(json!({
            "type": "tile",
            "tile_id": request["tile_id"],
            "tile_kind": request["tile_kind"],
            "tile_params": request["tile_params"],
        }));
        arrangement(bot_desktop(
            "s-ledger",
            "Ledger",
            &tiles,
            tiles.len() as i64 + 1,
        ))
    });
    let page = |world: &World, control: &str| {
        (world.screen().all(Target::role("button")).iter())
            .any(|node| node.name.as_deref() == Some(control))
    };

    world.gesture(|app| app.click(Target::role("button").name("Open instructions")));
    world.settle_until("the page opens on Instructions", |world| {
        world
            .screen()
            .find(Target::key("save-instructions"))
            .is_some()
    });
    assert!(!page(&world, "Remove bot"));

    world.gesture(|app| app.click(Target::role("button").name("Open profile")));
    world.settle_until("the open page turns to Profile", |world| {
        page(world, "Remove bot")
    });
    assert_eq!(world.daemon.sent_of("desktop_dock_tile").len(), 1);
}
