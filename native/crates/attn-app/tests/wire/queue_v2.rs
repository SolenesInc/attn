use std::collections::BTreeMap;

use attn_app::Action;
use attn_protocol::{Ask, InitialStateMessage, NeedsYou, Session};
use attn_testkit::{Daemon, Target, World};

use super::asks::{ask, question};
use super::queue::{ago, changes, one_desktop, queue, sent_ids, snoozed, turn};
use super::sidebar::{chord, session};

fn with_queue_v2(
    mut message: InitialStateMessage,
    asks: Vec<Ask>,
    queue_v2: bool,
) -> InitialStateMessage {
    let settings = message.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("queue_v2_enabled".into(), queue_v2.to_string());
    message.asks = Some(asks);
    message
}

fn asking(id: &str, ask: &str, minutes_ago: i64) -> Session {
    Session {
        needs_you: Some(NeedsYou {
            since: ago(minutes_ago),
            asks: Some(vec![ask.into()]),
        }),
        ..session(id, "working")
    }
}

fn cache(minutes_ago: i64) -> Ask {
    Ask {
        seed_id: Some("s-builds".into()),
        seed_title: Some("Faster builds".into()),
        ..ask(
            "a-cache",
            "gone",
            "Move the `build` cache?",
            minutes_ago,
            vec![question("q1", "one", "Move it?", &["Yes", "No"])],
        )
    }
}

fn release(minutes_ago: i64) -> Ask {
    let parts = vec![question("q1", "one", "Ship it?", &["Yes", "No"])];
    ask(
        "a-release",
        "working",
        "Ship the release?",
        minutes_ago,
        parts,
    )
}

/// An agent that waits, one that works with an open ask, and an ask whose agent closed.
fn three_places(queue_v2: bool) -> InitialStateMessage {
    let message = queue(one_desktop(vec![
        turn("stopped", 30),
        match queue_v2 {
            true => asking("working", "a-release", 20),
            false => session("working", "working"),
        },
        session("busy", "working"),
    ]));
    with_queue_v2(message, vec![release(20), cache(10)], queue_v2)
}

fn places(world: &World, well: &str) -> Vec<String> {
    (world.screen().descendants(Target::key(well)).into_iter())
        .filter(|node| node.role == "list-item")
        .filter_map(|node| node.name?.strip_prefix("Open ").map(str::to_owned))
        .collect()
}

fn said(world: &World, key: &str) -> String {
    let node = world.screen().get(Target::key(key));
    node.name.unwrap_or_default()
}

fn shown(world: &World) -> Vec<String> {
    sent_ids(world, "desktop_show_session")
}

fn dialog_shows(world: &World, subject: &str) -> bool {
    super::drawn_words(world, "asks.subject").is_some_and(|words| words.contains(subject))
}

#[test]
fn the_queue_holds_each_agent_once_with_its_asks_and_each_ask_with_no_agent_left() {
    let world = World::start(Daemon::scripted().state(three_places(true)));
    assert_eq!(
        places(&world, "queue.waiting-well"),
        ["stopped", "working", "Move the build cache?"]
    );
    assert_eq!(said(&world, "queue.waiting-head"), "3 waiting");
    assert_eq!(said(&world, "queue-turn.working.age"), "20m");
    assert_eq!(said(&world, "queue-ask.a-cache.age"), "10m");
    assert_eq!(
        said(&world, "queue-ask.a-cache.subtitle"),
        "no agent · Faster builds"
    );
    assert!(said(&world, "titlebar.asks").starts_with("Asks"));

    let world = World::start(Daemon::scripted().state(three_places(false)));
    assert_eq!(places(&world, "queue.waiting-well"), ["stopped"]);
    assert!(said(&world, "titlebar.asks").starts_with("2 open asks"));
}

#[test]
fn settling_the_agent_before_it_opens_an_ask_with_no_agent_left() {
    let stopped = turn("stopped", 30);
    let message = queue(one_desktop(vec![
        stopped.clone(),
        session("busy", "working"),
    ]));
    let state = with_queue_v2(message, vec![cache(10)], true);
    let mut world = World::start(Daemon::scripted().state(state));
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    assert_eq!(shown(&world), ["stopped"]);
    super::queue::daemon_shows(&mut world, &[&stopped], "stopped");

    world.gesture(|app| app.key(chord(Action::SessionSettle)));
    assert_eq!(sent_ids(&world, "settle_turn"), ["stopped"]);
    changes(&mut world, session("stopped", "idle"));
    world.settle_until("the ask with no agent left opens", |world| {
        dialog_shows(world, "cache?")
    });
}

#[test]
fn an_agent_on_screen_stays_there_when_its_ask_closes() {
    let state = with_queue_v2(
        queue(one_desktop(vec![
            asking("working", "a-release", 20),
            turn("next", 5),
        ])),
        vec![release(20)],
        true,
    );
    let mut world = World::start(Daemon::scripted().state(state));
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    assert_eq!(
        shown(&world),
        ["working"],
        "the ask makes the agent the oldest"
    );
    let working = session("working", "working");
    super::queue::daemon_shows(&mut world, &[&working], "working");

    changes(&mut world, working);
    assert_eq!(shown(&world), ["working"], "nobody settled a turn");
}

fn with_settings(mut message: InitialStateMessage, on: &[(&str, &str)]) -> InitialStateMessage {
    let settings = message.settings.get_or_insert_with(BTreeMap::new);
    settings.extend(on.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())));
    message
}

#[test]
fn the_sessions_module_lists_the_same_queue_in_the_sidebar_and_counts_it_in_the_title_bar() {
    let state = with_settings(
        three_places(true),
        &[
            ("modules_enabled", "true"),
            ("sidebar.screen", "sessions/sessions"),
        ],
    );
    let mut world = World::start(Daemon::scripted().state(state));
    super::module_kept_data::keep_data(&world, "sessions");
    world.daemon.emit(super::modules::the_sessions_module());
    world.settle_until("the module lists the queue", |world| {
        places(world, "module.sidebar") == ["stopped", "working", "Move the build cache?"]
    });
    let words = super::drawn_words(&world, "module.sidebar").unwrap_or_default();
    for said in ["3 waiting", "no agent · Faster builds", "20m", "10m"] {
        assert!(words.contains(said), "{said:?} in {words}");
    }

    let row = Target::role("list-item").name("Open Move the build cache?");
    world.gesture(|app| app.click(row));
    world.settle_until("the ask with no agent left opens", |world| {
        dialog_shows(world, "cache?")
    });
    world.gesture(|app| app.press("escape"));

    world.gesture(|app| app.key(chord(Action::SessionToggleSidebar)));
    world.settle_until("the title bar counts the queue", |world| {
        (world.screen().find(Target::key("sessions-bar.pill")))
            .and_then(|pill| pill.name)
            .is_some_and(|said| said.starts_with("3 waiting"))
    });
}

#[test]
fn an_agent_whose_snooze_runs_out_comes_back_to_the_module_list() {
    let agents = vec![snoozed("resting", 5), session("busy", "working")];
    let state = with_settings(
        with_queue_v2(queue(one_desktop(agents)), vec![], true),
        &[
            ("modules_enabled", "true"),
            ("sidebar.screen", "sessions/sessions"),
        ],
    );
    let mut world = World::start(Daemon::scripted().state(state));
    super::module_kept_data::keep_data(&world, "sessions");
    world.daemon.emit(super::modules::the_sessions_module());
    world.settle_until("the module draws the list", |world| {
        super::drawn_words(world, "module.sidebar").is_some_and(|words| words.contains("1 snoozed"))
    });

    world.advance(std::time::Duration::from_secs(5 * 60));
    world.settle_until("the agent is in the queue again", |world| {
        places(world, "module.sidebar") == ["resting"]
    });
}

#[test]
fn homes_sessions_screen_has_one_list_of_what_waits_for_the_user() {
    let state = with_settings(three_places(true), &[]);
    let world = super::module_sessions_home::opened_with(state, vec![]);
    super::module_sessions_home::says_in_order(
        &world,
        &[
            "YOUR TURN",
            "3",
            "stopped",
            "30m ago",
            "working",
            "20m ago",
            "Move the build cache?",
            "10m ago",
            "no agent · Faster builds",
            "WORKING",
            "busy",
        ],
    );
    let words = super::drawn_words(&world, "tile.tile-sessions").unwrap_or_default();
    assert!(!words.contains("ASKS"), "{words}");
}
