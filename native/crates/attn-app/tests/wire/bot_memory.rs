use std::sync::{Arc, Mutex};

use attn_protocol::{
    Bot, BotFact, BotFactVersion, BotMemoryMessage, BotQuote, BotVersionsMessage,
    BotsUpdatedMessage, InitialStateMessage, Profile, ProfileID,
};
use attn_testkit::{Daemon, Target, World, message, push};
use serde_json::{Value, json};

use super::bots::{bot, bot_desktop, bot_session, the_bots_module, with_bots};

const CHANGES: [&str; 4] = [
    "bot_memory_set",
    "bot_memory_keep",
    "bot_memory_remove",
    "bot_memory_revert",
];

/// What the bot remembers at the home, which every change replaces with what comes next.
#[derive(Clone, Default)]
struct Home(Arc<Mutex<Held>>);

#[derive(Default)]
struct Held {
    memory: Vec<BotFact>,
    next: Vec<Vec<BotFact>>,
    changes: i64,
    refuses: Option<&'static str>,
}

fn iris(memory_version: i64) -> Bot {
    Bot {
        memory_version,
        ..bot("iris", "Iris", "s-iris")
    }
}

fn words(words: &str, day: u8) -> Option<BotQuote> {
    Some(BotQuote {
        words: words.into(),
        at: format!("2026-11-{day}T08:57:00Z"),
    })
}

fn version(version: i64, text: &str, quote: Option<BotQuote>) -> BotFactVersion {
    BotFactVersion {
        version,
        text: text.into(),
        quote,
        saved_at: "2026-11-12T08:57:00Z".into(),
        ..BotFactVersion::default()
    }
}

fn rent() -> BotFact {
    let versions = vec![
        version(
            2,
            "The rent limit is 4 000 a month",
            words("4 000 is fine", 12),
        ),
        version(
            1,
            "The rent limit is 3 500 a month",
            words("3 500 at most", 10),
        ),
    ];
    BotFact { fact: 1, versions }
}

fn bedrooms(doubt: Option<BotQuote>) -> BotFact {
    let newest = BotFactVersion {
        doubt,
        ..version(
            2,
            "The flat needs three bedrooms",
            words("three bedrooms", 10),
        )
    };
    BotFact {
        fact: 2,
        versions: vec![
            newest,
            version(
                1,
                "The flat needs three bedrooms",
                words("three bedrooms", 10),
            ),
        ],
    }
}

impl Home {
    fn holding(memory: Vec<BotFact>) -> Home {
        let home = Home::default();
        home.0.lock().unwrap().memory = memory;
        home
    }

    fn then_holds(&self, memory: Vec<BotFact>) {
        self.0.lock().unwrap().next.push(memory);
    }

    fn refuses(&self, why: &'static str) {
        self.0.lock().unwrap().refuses = Some(why);
    }

    fn serve(&self, daemon: &Daemon) {
        daemon.on("bot_versions_get", |_: &Value| {
            message(BotVersionsMessage {
                bot: "iris".into(),
                ..BotVersionsMessage::new()
            })
        });
        let home = self.clone();
        daemon.on("bot_memory_get", move |request| {
            message(BotMemoryMessage {
                bot: request["bot"].as_str().unwrap().into(),
                facts: home.0.lock().unwrap().memory.clone(),
                ..BotMemoryMessage::new()
            })
        });
        for change in CHANGES {
            let home = self.clone();
            daemon.on(change, move |request| {
                let mut held = home.0.lock().unwrap();
                let id = &request["request_id"];
                if let Some(why) = held.refuses.take() {
                    return vec![json!({"event": "command_outcome", "request_id": id, "outcome": "refused", "reason": why})];
                }
                held.memory = held.next.remove(0);
                held.changes += 1;
                vec![
                    push(message(BotsUpdatedMessage {
                        profile_id: ProfileID::new("work"),
                        bots: vec![iris(held.changes)],
                        ..BotsUpdatedMessage::new()
                    })),
                    json!({"event": "command_outcome", "request_id": id, "outcome": "ok"}),
                ]
            });
        }
    }
}

fn start(home: &Home, cards: &Value) -> World {
    let params =
        json!({"module": "bots", "screen": "page", "subject": {"bot": "iris"}}).to_string();
    let page = json!({"type": "tile", "tile_id": "page-tile", "tile_kind": "module", "tile_params": params});
    let initial = with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/desktop_1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![bot_desktop("s-iris", "Iris", &[page], 1)]),
            sessions: Some(vec![bot_session("s-iris", "iris", "Iris", "idle")]),
            bots: Some(vec![iris(0)]),
            ..InitialStateMessage::new()
        },
        true,
    );
    let daemon = Daemon::scripted().state(initial);
    home.serve(&daemon);
    let mut world = World::start_sized(daemon, (1600.0, 1200.0));
    world.daemon.emit(the_bots_module());
    world.open_desktop();
    world.daemon.deliver(
        "wire-client/s-iris",
        1,
        true,
        &json!([{"_tag": "timeline", "timeline": {"conversation": "c1", "rows": cards, "state": {"status": "idle"}}}]),
    );
    world.settle();
    world
}

fn has(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn click(world: &mut World, key: &str) {
    world.gesture(|app| app.click(Target::key(key)));
    world.settle();
}

fn press(world: &mut World, name: &str) {
    world.gesture(|app| app.click(Target::role("button").name(name)));
    world.settle();
}

fn says(world: &World, key: &str) -> Option<String> {
    let node = world.screen().find(Target::key(key))?;
    node.value.or(node.name)
}

fn draws(world: &World, key: &str, words: &str) -> bool {
    let nodes = world.screen().descendants(Target::key(key));
    let mut drawn = nodes
        .into_iter()
        .filter_map(|node| node.name.or(node.value));
    drawn.any(|drawn| drawn.lines().any(|line| line == words))
}

fn last(world: &World, command: &str) -> Value {
    let sent = world.daemon.sent_of(command);
    let sent = sent.last().unwrap_or_else(|| panic!("no {command} sent"));
    let mut sent = Value::clone(sent);
    sent.as_object_mut().unwrap().remove("request_id");
    sent.as_object_mut().unwrap().remove("cmd");
    sent
}

#[test]
fn a_person_reads_what_a_bot_remembers_settles_a_doubt_edits_removes_and_adds() {
    let doubt = words("two bedrooms and a study", 14);
    let home = Home::holding(vec![rent(), bedrooms(doubt)]);
    let mut world = start(&home, &json!([]));
    world.settle_until("the bot's page draws", |world| has(world, "tab.memory"));
    click(&mut world, "tab.memory");
    world.settle_until("the facts are listed", |world| has(world, "memory.list"));
    assert_eq!(
        says(&world, "memory.1.said").as_deref(),
        Some("You said “4 000 is fine” · 12 Nov")
    );
    assert_eq!(
        says(&world, "memory.2.doubt").as_deref(),
        Some("Not sure: later you said “two bedrooms and a study” · 14 Nov")
    );
    assert!(!has(&world, "memory.1.doubt"));

    click(&mut world, "memory.1.open");
    assert!(draws(
        &world,
        "memory.details",
        "Before: The rent limit is 3 500 a month"
    ));
    assert!(draws(
        &world,
        "memory.details",
        "You said “3 500 at most” · 10 Nov"
    ));
    assert!(!has(&world, "memory.keep"));

    click(&mut world, "memory.2.open");
    home.then_holds(vec![rent(), bedrooms(None)]);
    click(&mut world, "memory.keep");
    world.settle_until("the doubt is gone", |world| !has(world, "memory.2.doubt"));
    assert_eq!(
        last(&world, "bot_memory_keep"),
        json!({"bot": "iris", "fact": 2, "version": 2})
    );

    click(&mut world, "memory.edit");
    home.refuses("version 2 is not the newest version of fact 2");
    world.gesture(|app| {
        app.press("end");
        app.type_text(", or two");
        app.press("enter");
    });
    world.settle_until("the form says why", |world| {
        has(world, "memory.form.refused")
    });
    home.then_holds(vec![rent()]);
    click(&mut world, "memory.save");
    world.settle_until("the form is closed", |world| !has(world, "memory.form"));
    assert_eq!(
        last(&world, "bot_memory_set"),
        json!({"bot": "iris", "fact": 2, "version": 2, "text": "The flat needs three bedrooms, or two"})
    );

    click(&mut world, "memory.1.open");
    let removed = BotFactVersion {
        removed: true,
        ..version(3, "The rent limit is 4 000 a month", None)
    };
    home.then_holds(vec![BotFact {
        fact: 1,
        versions: vec![removed],
    }]);
    click(&mut world, "memory.remove");
    world.settle_until("nothing is left", |world| has(world, "memory.none"));
    assert_eq!(
        last(&world, "bot_memory_remove"),
        json!({"bot": "iris", "fact": 1, "version": 2})
    );

    click(&mut world, "memory.new");
    home.then_holds(vec![BotFact {
        fact: 3,
        versions: vec![version(1, "Vera is six", None)],
    }]);
    world.gesture(|app| {
        app.type_text("Vera is six");
        app.press("enter");
    });
    world.settle_until("the new fact is listed", |world| {
        has(world, "memory.3.said")
    });
    assert_eq!(
        says(&world, "memory.3.said").as_deref(),
        Some("You wrote this here · 12 Nov")
    );
    assert_eq!(
        last(&world, "bot_memory_set"),
        json!({"bot": "iris", "text": "Vera is six"})
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_changed_fact_is_one_line_in_the_chat_that_opens_to_what_changed_and_reverts() {
    let home = Home::holding(vec![rent()]);
    let card = json!([{"_tag": "card", "id": "card/k1", "entry": 1, "module": "bots", "screen": "change",
        "subject": {"bot": "iris", "what": "memory", "fact": 1, "version": 2, "change": "changed",
            "name": "The rent limit is 4 000 a month"},
        "text": "Changed in memory: The rent limit is 4 000 a month"}]);
    let mut world = start(&home, &card);
    let line = "Changed in memory: The rent limit is 4 000 a month";
    world.settle_until("the line draws", |world| {
        (world.screen().find(Target::role("button").name(line))).is_some()
    });
    assert!(!draws(&world, "tile.p-bot", "Revert"));
    press(&mut world, line);
    for drawn in [
        "− The rent limit is 3 500 a month",
        "− “3 500 at most”",
        "+ The rent limit is 4 000 a month",
        "+ “4 000 is fine”",
    ] {
        assert!(draws(&world, "tile.p-bot", drawn), "{drawn}");
    }

    press(&mut world, "Open memory");
    world.settle_until("the page shows the fact", |world| {
        has(world, "memory.details")
    });

    let mut reverted = rent();
    let back = BotFactVersion {
        restored_from: Some(1),
        ..version(
            3,
            "The rent limit is 3 500 a month",
            words("3 500 at most", 10),
        )
    };
    reverted.versions.insert(0, back);
    home.then_holds(vec![reverted]);
    press(&mut world, "Revert");
    assert_eq!(
        last(&world, "bot_memory_revert"),
        json!({"bot": "iris", "fact": 1, "version": 2})
    );
    world.settle_until("the card says that it was reverted", |world| {
        draws(world, "tile.p-bot", "Reverted")
    });
    assert!(!draws(
        &world,
        "memory.details",
        "Before: The rent limit is 4 000 a month"
    ));
}
