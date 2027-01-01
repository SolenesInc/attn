use std::time::Duration;

use attn_protocol::{
    Ask, AsksUpdatedMessage, BotExchange, BotExchangeMessage, BotExchangesMessage,
    BotsUpdatedMessage, InitialStateMessage, Profile, ProfileID, SessionsUpdatedMessage,
};
use attn_testkit::{Daemon, Target, World};
use serde_json::{Value, json};

use super::bots::{bot, bot_desktop, bot_session, the_bots_module, with_bots};
use super::chat_tile::{focused, in_error_ink};

const IRIS: &str = "s-iris";
const LEDGER: &str = "s-ledger";

fn message(id: &str, from: &str, text: &str) -> BotExchangeMessage {
    BotExchangeMessage {
        id: id.into(),
        from: from.into(),
        text: text.into(),
        answer_wanted: false,
        sent_at: format!("2026-12-28T10:4{}:00Z", &id[id.len() - 1..]),
        error: None,
    }
}

fn asks(id: &str, from: &str, text: &str) -> BotExchangeMessage {
    BotExchangeMessage {
        answer_wanted: true,
        ..message(id, from, text)
    }
}

fn name_of(bot: &str) -> String {
    bot[..1].to_uppercase() + &bot[1..]
}

fn exchange(from: &str, to: &str, messages: Vec<BotExchangeMessage>) -> BotExchange {
    BotExchange {
        id: messages[0].id.clone(),
        from: from.into(),
        from_name: name_of(from),
        to: to.into(),
        to_name: name_of(to),
        group: None,
        messages,
        ask: None,
    }
}

fn not_started(message: BotExchangeMessage) -> BotExchangeMessage {
    BotExchangeMessage {
        error: Some("Its usage limit is reached until 16:00.".into()),
        ..message
    }
}

fn line(exchange: &str) -> Value {
    json!({"_tag": "card", "id": format!("card/exchange/{exchange}"), "entry": 3, "module": "bots", "screen": "exchange",
           "subject": {"exchange": exchange, "session": IRIS}, "text": "Asked Ledger"})
}

/// Iris's chat, with the line of the exchange bm-1 below what she said.
fn iris_chat() -> World {
    let state = with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/desktop_1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![bot_desktop(IRIS, "Iris", &[], 1)]),
            sessions: Some(vec![
                bot_session(IRIS, "iris", "Iris", "idle"),
                bot_session(LEDGER, "ledger", "Ledger", "idle"),
            ]),
            bots: Some(vec![
                bot("iris", "Iris", IRIS),
                bot("ledger", "Ledger", LEDGER),
            ]),
            ..InitialStateMessage::new()
        },
        true,
    );
    let mut world = World::start_sized(Daemon::scripted().state(state), (1400.0, 900.0));
    world.daemon.emit(the_bots_module());
    world.open_desktop();
    let rows = [
        json!({"_tag": "assistant", "id": "a1", "entry": 1, "text": "I'll check that with Ledger."}),
        line("bm-1"),
    ];
    world.daemon.deliver(
        &format!("wire-client/{IRIS}"),
        1,
        true,
        &json!([{"_tag": "timeline", "timeline": {"conversation": "c1", "rows": rows, "state": {}}}]),
    );
    world.settle();
    world
}

fn read(world: &mut World, exchanges: Vec<BotExchange>) {
    world.daemon.emit(BotExchangesMessage {
        exchange: "bm-1".into(),
        exchanges,
        ..BotExchangesMessage::new()
    });
    world.settle();
}

fn head(world: &World) -> Option<String> {
    let node = (world.screen()).find(Target::key("exchange.head".to_owned()))?;
    node.name.or(node.value)
}

fn shows(world: &mut World, label: &str) {
    world.settle_until(label, |world| head(world).as_deref() == Some(label));
}

fn says(world: &World, words: &str) -> bool {
    (world.screen().descendants(Target::key("tile.p-bot")).iter())
        .any(|node| node.name.as_deref() == Some(words) || node.value.as_deref() == Some(words))
}

fn times_asked(world: &World) -> usize {
    world.daemon.sent_of("bot_exchanges_get").len()
}

const COST: &str = "What can a home cost?";

#[test]
fn the_line_says_what_came_last_from_the_side_of_the_bot_whose_chat_it_is_in() {
    let answer = "18 000 kr at most.\nWith electricity.";
    let mut world = iris_chat();
    for (label, messages) in [
        (
            "Asked Ledger, What can a home cost?",
            vec![asks("bm-1", "iris", COST)],
        ),
        (
            "Ledger answered, 18 000 kr at most.",
            vec![
                asks("bm-1", "iris", COST),
                message("bm-2", "ledger", answer),
            ],
        ),
        (
            "Ledger asked, Is heating in the rent?",
            vec![
                asks("bm-1", "iris", COST),
                message("bm-2", "ledger", answer),
                asks("bm-3", "ledger", "Is heating in the rent?"),
            ],
        ),
        (
            "Ledger answered, It is.",
            vec![
                asks("bm-1", "iris", COST),
                asks("bm-2", "iris", "Is heating in the rent?"),
                message("bm-3", "ledger", answer),
                message("bm-4", "ledger", "It is."),
            ],
        ),
        (
            "Told Ledger, We signed.",
            vec![message("bm-1", "iris", "We signed.")],
        ),
        (
            "No answer from Ledger, It could not start",
            vec![not_started(asks("bm-1", "iris", COST))],
        ),
        (
            "Told Ledger, It could not start",
            vec![not_started(message("bm-1", "iris", "We signed."))],
        ),
        (
            "Ledger asked, What can a home cost?",
            vec![asks("bm-1", "ledger", COST)],
        ),
        (
            "Answered Ledger, 18 000 kr at most.",
            vec![
                asks("bm-1", "ledger", COST),
                message("bm-2", "iris", answer),
            ],
        ),
        (
            "Ledger wrote, We signed.",
            vec![message("bm-1", "ledger", "We signed.")],
        ),
        (
            "Ledger asked, What can a home cost?",
            vec![not_started(asks("bm-1", "ledger", COST))],
        ),
    ] {
        let began = messages[0].from.clone();
        let other = if began == "iris" { "ledger" } else { "iris" };
        read(&mut world, vec![exchange(&began, other, messages)]);
        shows(&mut world, label);
    }
}

#[test]
fn a_changed_bot_has_the_line_read_again_and_the_keyboard_opens_and_closes_its_messages() {
    let mut world = iris_chat();
    let asked = asks("bm-1", "iris", COST);
    read(
        &mut world,
        vec![exchange("iris", "ledger", vec![asked.clone()])],
    );
    shows(&mut world, "Asked Ledger, What can a home cost?");
    let before = times_asked(&world);
    world.daemon.emit(BotsUpdatedMessage {
        profile_id: ProfileID::new("work"),
        bots: vec![bot("iris", "Iris", IRIS), bot("ledger", "Ledger", LEDGER)],
        ..BotsUpdatedMessage::new()
    });
    world.settle_until("the app asks for the exchange again", |world| {
        times_asked(world) == before + 1
    });
    let answer = message("bm-2", "ledger", "18 000 kr at most.");
    read(
        &mut world,
        vec![exchange("iris", "ledger", vec![asked, answer])],
    );
    shows(&mut world, "Ledger answered, 18 000 kr at most.");
    assert_eq!(times_asked(&world), before + 1, "nothing else changed");

    let mut stops = Vec::new();
    while focused(&world).as_deref() != Some("tile.s-iris:card:exchange:bm-1:exchange.head") {
        world.gesture(|app| app.press("tab"));
        assert!(
            !stops.contains(&focused(&world)),
            "Tab never reaches the line: {stops:?}"
        );
        stops.push(focused(&world));
    }
    assert!(!says(&world, COST));
    world.gesture(|app| app.press("space"));
    world.settle_until("both messages show", |world| {
        says(world, COST) && says(world, "18 000 kr at most.")
    });
    world.gesture(|app| app.press("space"));
    world.settle_until("they are folded again", |world| !says(world, COST));
}

#[test]
fn an_ask_of_the_other_bot_shows_on_the_line_until_it_is_answered_and_its_mark_opens_the_question()
{
    let mut world = iris_chat();
    let ask = Ask {
        id: "a-1".into(),
        session_id: attn_protocol::SessionID::new(LEDGER),
        subject: "Move 5 000 kr to the flat account?".into(),
        ..Ask::default()
    };
    let asks_are = |world: &mut World, asks: Vec<Ask>| {
        world.daemon.emit(AsksUpdatedMessage {
            profile_id: ProfileID::new("work"),
            asks,
            ..AsksUpdatedMessage::new()
        });
    };
    asks_are(&mut world, vec![ask.clone()]);
    let asked = asks("bm-1", "iris", "Please move 5 000 kr.");
    let first = message("bm-2", "ledger", "I need a yes first.");
    for messages in [vec![asked.clone(), first], vec![asked]] {
        read(
            &mut world,
            vec![BotExchange {
                ask: Some("a-1".into()),
                ..exchange("iris", "ledger", messages)
            }],
        );
        shows(
            &mut world,
            "Ledger asks you, Move 5 000 kr to the flat account?",
        );
    }
    asks_are(&mut world, Vec::new());
    shows(&mut world, "Asked Ledger, Please move 5 000 kr.");
    asks_are(&mut world, vec![ask]);
    shows(
        &mut world,
        "Ledger asks you, Move 5 000 kr to the flat account?",
    );
    world.gesture(|app| app.click(Target::key("exchange.question".to_owned())));
    let shown = world.daemon.sent_of("desktop_show_session");
    assert_eq!(shown.last().unwrap()["session_id"], LEDGER);
}

#[test]
fn several_bots_asked_in_one_turn_share_a_line_that_counts_the_answers() {
    let mut world = iris_chat();
    let of_group = |id: &str, to: &str, answer: Option<&str>| {
        let mut messages = vec![asks(id, "iris", "Is anything planned?")];
        messages.extend(answer.map(|answer| message("bm-9", to, answer)));
        BotExchange {
            group: Some("bm-1".into()),
            ..exchange("iris", to, messages)
        }
    };
    let three = |ledger, fern| {
        vec![
            of_group("bm-1", "ledger", ledger),
            of_group("bm-2", "fern", fern),
            of_group("bm-3", "atlas", None),
        ]
    };
    world.daemon.emit(BotExchangesMessage {
        exchange: "bm-2".into(),
        exchanges: three(None, None),
        ..BotExchangesMessage::new()
    });
    shows(&mut world, "Asked 3 bots, 0 of 3 have answered");
    read(&mut world, three(Some("Nothing."), Some("Lunch at 13.")));
    shows(&mut world, "Asked 3 bots, 2 of 3 have answered");
}

fn line_moves(world: &mut World) -> bool {
    let look = |world: &mut World| world.pixels_when("exchange.head", |_| true).rgba().to_vec();
    let before = look(world);
    (0..10).any(|_| {
        world.play(Duration::from_millis(100));
        look(world) != before
    })
}

#[test]
fn only_a_line_that_waits_for_a_bot_at_work_moves() {
    let mut world = iris_chat();
    let ledger_is = |world: &mut World, state: &str| {
        world.daemon.emit(SessionsUpdatedMessage {
            sessions: Some(vec![
                bot_session(IRIS, "iris", "Iris", "idle"),
                bot_session(LEDGER, "ledger", "Ledger", state),
            ]),
            ..SessionsUpdatedMessage::new()
        });
        world.settle();
    };
    let asked = asks("bm-1", "iris", COST);
    let answer = message("bm-2", "ledger", "18 000 kr at most.");
    let waits = exchange("iris", "ledger", vec![asked.clone()]);
    read(&mut world, vec![waits.clone()]);
    shows(&mut world, "Asked Ledger, What can a home cost?");
    assert!(!line_moves(&mut world), "Ledger does not work yet");
    assert!(world.runtime_is_at_rest());
    ledger_is(&mut world, "working");
    shows(&mut world, "Asked Ledger, busy, What can a home cost?");
    assert!(line_moves(&mut world), "Ledger works on it");
    for (label, done) in [
        (
            "Ledger answered, 18 000 kr at most.",
            exchange("iris", "ledger", vec![asked, answer]),
        ),
        (
            "Told Ledger, We signed.",
            exchange(
                "iris",
                "ledger",
                vec![message("bm-1", "iris", "We signed.")],
            ),
        ),
        (
            "Ledger asked, What can a home cost?",
            exchange("ledger", "iris", vec![asks("bm-1", "ledger", COST)]),
        ),
    ] {
        read(&mut world, vec![done]);
        shows(&mut world, label);
        assert!(!line_moves(&mut world), "nothing waits: {label}");
        read(&mut world, vec![waits.clone()]);
        assert!(line_moves(&mut world), "Ledger works on it");
    }
    let group = |id: &str, to: &str, answer: Option<&str>| {
        let mut messages = vec![asks(id, "iris", COST)];
        messages.extend(answer.map(|answer| message("bm-9", to, answer)));
        BotExchange {
            group: Some("bm-1".into()),
            ..exchange("iris", to, messages)
        }
    };
    let two = |ledger| vec![group("bm-1", "ledger", ledger), group("bm-2", "fern", None)];
    read(&mut world, two(None));
    shows(&mut world, "Asked 2 bots, busy, 0 of 2 have answered");
    assert!(line_moves(&mut world), "Ledger works, Fern does not");
    read(&mut world, two(Some("Nothing.")));
    shows(&mut world, "Asked 2 bots, 1 of 2 have answered");
    assert!(
        !line_moves(&mut world),
        "Ledger answered, Fern does not work"
    );
    read(&mut world, two(None));
    ledger_is(&mut world, "idle");
    assert!(!line_moves(&mut world), "Ledger stopped");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_message_that_the_other_bot_did_not_get_is_said_in_the_error_ink() {
    let mut world = iris_chat();
    let lost = exchange(
        "iris",
        "ledger",
        vec![not_started(asks("bm-1", "iris", COST))],
    );
    read(&mut world, vec![lost]);
    shows(&mut world, "No answer from Ledger, It could not start");
    let words = ["No answer from Ledger", "It could not start"];
    in_error_ink(&world, &words, world.runtime().env.system_dark);
}
