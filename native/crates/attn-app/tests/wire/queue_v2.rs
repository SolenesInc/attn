use std::collections::BTreeMap;

use attn_app::Action;
use attn_protocol::{
    Ask, AskAnswerResultMessage, AskCommand, BuiltinDelegationRole, InitialStateMessage, NeedsYou,
    ProfileID, QueueOrder, QueueOrderUpdatedMessage, QueuePlace, Session, SessionDelegationRole,
    SessionID, SettingsUpdatedMessage,
};
use attn_testkit::{Answer, Daemon, Target, World};

use super::asks::{
    ask, checked, click, daemon_with, has, letter, picked, prose, question, recommending, replied,
    sent_answers, update_asks,
};
use super::chat_tile::{COMPOSER, focused, two_chats_with};
use super::desktops::key_label;
use super::queue::{ago, changes, one_desktop, plain, queue, sent_ids, snoozed, turn};
use super::sidebar::{chord, session};

/// The home's order of `places`, where an id that starts with "a-" is an ask's. What comes after
/// each is `next`, or the place below it where `next` is empty.
fn order(revision: i64, places: &[&str], next: &[Option<&str>]) -> QueueOrder {
    let at = |id: &str| places.iter().position(|place| *place == id).unwrap() as i64;
    let below = |i: usize| (places.len() > 1).then(|| ((i + 1) % places.len()) as i64);
    let place = |(i, id): (usize, &&str)| QueuePlace {
        ask_id: id.starts_with("a-").then(|| (*id).to_owned()),
        session_id: (!id.starts_with("a-")).then(|| SessionID::new(*id)),
        next: next.get(i).map_or_else(|| below(i), |next| next.map(at)),
    };
    QueueOrder {
        revision,
        places: places.iter().enumerate().map(place).collect(),
    }
}

/// The home sends its order, as it does after the change that made it.
fn orders(world: &mut World, order: Option<QueueOrder>) {
    world.daemon.emit(QueueOrderUpdatedMessage {
        profile_id: ProfileID::new("work"),
        queue_order: order,
        ..QueueOrderUpdatedMessage::default()
    });
    world.settle();
}

fn in_order(mut message: InitialStateMessage, places: &[&str]) -> InitialStateMessage {
    message.queue_order = Some(order(1, places, &[]));
    message
}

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
    let message = with_queue_v2(message, vec![release(20), cache(10)], queue_v2);
    match queue_v2 {
        true => in_order(message, &["stopped", "working", "a-cache"]),
        false => message,
    }
}

fn places(world: &World, well: &str) -> Vec<String> {
    if !has(world, well) {
        return Vec::new();
    }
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
    let state = in_order(state, &["stopped", "a-cache"]);
    let mut world = World::start(Daemon::scripted().state(state));
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    assert_eq!(shown(&world), ["stopped"]);
    super::queue::daemon_shows(&mut world, &[&stopped], "stopped");

    world.gesture(|app| app.key(chord(Action::SessionSettle)));
    assert_eq!(sent_ids(&world, "settle_turn"), ["stopped"]);
    changes(&mut world, session("stopped", "idle"));
    orders(&mut world, Some(order(2, &["a-cache"], &[])));
    world.settle_until("the ask with no agent left opens", |world| {
        dialog_shows(world, "cache?")
    });
}

#[test]
fn the_answer_to_an_ask_with_no_agent_left_opens_the_next_place_in_the_queue() {
    let agents = vec![asking("working", "a-release", 20), turn("next", 5)];
    let asks = vec![release(20), cache(10)];
    let message = with_queue_v2(queue(one_desktop(agents)), asks.clone(), true);
    let message = in_order(message, &["working", "a-cache", "next"]);
    let settings = [("queue_mode_enabled", "true"), ("queue_v2_enabled", "true")];
    let mut world = World::start(daemon_with(message, asks, &settings));
    world.daemon.answer_in_turn("ask_answer", [Answer::Hold]);
    let row = Target::role("list-item").name("Open Move the build cache?");
    world.gesture(|app| app.click(row));
    assert!(dialog_shows(&world, "cache?"));
    letter(&mut world, "1");
    world.gesture(|app| app.press("mod+enter"));

    let answer = vec![picked("q1", &["Yes"])];
    update_asks(
        &mut world,
        vec![release(20), replied(cache(10), answer, None)],
    );
    orders(&mut world, Some(order(2, &["working", "next"], &[])));
    let sent = world.daemon.sent_of("ask_answer").remove(0);
    world.daemon.reply_to(
        &sent,
        AskAnswerResultMessage {
            ask_id: "a-cache".into(),
            success: true,
            ..AskAnswerResultMessage::new()
        },
    );
    world.settle();
    assert!(!has(&world, "asks.rail"), "the dialog closes");
    assert_eq!(shown(&world).last().map(String::as_str), Some("next"));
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
    let state = in_order(state, &["working", "next"]);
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
    orders(&mut world, Some(order(2, &["next"], &[])));
    assert_eq!(shown(&world), ["working"], "nobody settled a turn");
}

pub(super) fn with_settings(
    mut message: InitialStateMessage,
    on: &[(&str, &str)],
) -> InitialStateMessage {
    let settings = message.settings.get_or_insert_with(BTreeMap::new);
    settings.extend(on.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())));
    message
}

#[test]
fn the_sessions_module_lists_the_same_queue_in_the_sidebar_and_counts_it_in_the_title_bar() {
    let state = with_settings(
        three_places(true),
        &[("sidebar.screen", "sessions/sessions")],
    );
    let mut world = World::start(Daemon::scripted().state(state));
    super::module_kept_data::keep_data(&world, "sessions");
    world.daemon.emit(super::modules::the_sessions_module());
    world.settle_until("the module lists the queue", |world| {
        places(world, "module.sidebar") == ["stopped", "working", "Move the build cache?"]
    });
    let words = super::drawn_words(&world, "module.sidebar").unwrap_or_default();
    for said in ["3 waiting", "20m", "10m"] {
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
        in_order(with_queue_v2(queue(one_desktop(agents)), vec![], true), &[]),
        &[("sidebar.screen", "sessions/sessions")],
    );
    let mut world = World::start(Daemon::scripted().state(state));
    super::module_kept_data::keep_data(&world, "sessions");
    world.daemon.emit(super::modules::the_sessions_module());
    world.settle_until("the module draws the list", |world| {
        super::drawn_words(world, "module.sidebar").is_some_and(|words| words.contains("1 snoozed"))
    });

    world.advance(std::time::Duration::from_secs(5 * 60));
    changes(&mut world, turn("resting", 30));
    orders(&mut world, Some(order(2, &["resting"], &[])));
    world.settle_until("the agent is in the queue again", |world| {
        places(world, "module.sidebar") == ["resting"]
    });
}

#[test]
fn homes_sessions_screen_has_one_list_of_what_waits_for_the_user() {
    let state = three_places(true);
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
            "no agent · Faster builds",
            "10m ago",
            "WORKING",
            "busy",
        ],
    );
    let words = super::drawn_words(&world, "tile.tile-sessions").unwrap_or_default();
    assert!(!words.contains("ASKS"), "{words}");
}

/// The builder waits with a question, a notice and its terminal, and another agent after it.
fn builder(asks: &[&str]) -> Session {
    Session {
        needs_you: Some(NeedsYou {
            since: ago(30),
            asks: Some(asks.iter().map(|id| (*id).to_owned()).collect()),
        }),
        ..turn("builder", 20)
    }
}

fn rollout() -> Ask {
    let parts = vec![recommending(
        question("q1", "one", "Ship it?", &["Yes", "No"]),
        "Yes",
    )];
    ask("a-rollout", "builder", "Ship the rollout?", 30, parts)
}

fn flaky() -> Ask {
    ask(
        "a-flaky",
        "builder",
        "One flaky test is fixed",
        25,
        vec![prose("It waited on a clock.")],
    )
}

fn waiting_builder(queue_v2: bool) -> World {
    let agents = vec![builder(&["a-rollout", "a-flaky"]), turn("next", 5)];
    let asks = vec![rollout(), flaky()];
    let mut message = with_queue_v2(queue(one_desktop(agents)), asks.clone(), queue_v2);
    if queue_v2 {
        message = in_order(message, &["builder", "next"]);
    }
    for pane in (message.desktops.iter_mut().flatten()).flat_map(|d| &mut d.panes) {
        pane.runtime_id = attn_protocol::TerminalID::new(format!("r-{}", pane.session_id));
    }
    let settings = message.settings.clone().unwrap_or_default();
    let settings: Vec<_> = (settings.iter())
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    World::start(daemon_with(message, asks, &settings))
}

/// What each thing on the builder's track reads as, in order, with a star at what its tile shows.
fn track(world: &World) -> Vec<String> {
    let Some(track) = world.screen().find(Target::key("tile.p0.track")) else {
        return vec![];
    };
    (world
        .screen()
        .descendants(Target::key(track.key.unwrap()))
        .into_iter())
    .filter(|node| node.role == "button")
    .map(|node| {
        let current = node.states.iter().any(|state| state == "selected");
        let star = if current { "*" } else { "" };
        format!("{star}{}", node.name.unwrap_or_default())
    })
    .collect()
}

fn in_the_tile(world: &World) -> Option<String> {
    (world
        .screen()
        .descendants(Target::key("tile.p0"))
        .into_iter())
    .find(|node| node.key.as_deref() == Some("asks.ask"))
    .and_then(|node| node.name)
}

fn typed(world: &World) -> usize {
    world.daemon.sent_of("pty_input").len()
}

#[test]
fn an_agent_opens_on_its_oldest_ask_and_each_answer_brings_what_it_still_wants_then_the_next_agent()
{
    let mut world = waiting_builder(true);
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    assert_eq!(in_the_tile(&world).as_deref(), Some("Ship the rollout?"));
    assert!(!has(&world, "asks.rail"), "the dialog stays closed");
    assert_eq!(
        track(&world),
        ["*Ship the rollout?", "One flaky test is fixed", "Terminal"]
    );
    assert_eq!(said(&world, "asks.more"), "1 more waiting on this agent");
    assert!(!has(&world, "tile.p0.settle"), "an ask has no Settle");
    super::asks::rest_but_for_ages(&mut world);

    letter(&mut world, "1");
    world.gesture(|app| app.press("mod+enter"));
    assert_eq!(sent_answers(&world)[0]["ask_id"], "a-rollout");
    let answered = replied(rollout(), vec![picked("q1", &["Yes"])], None);
    update_asks(&mut world, vec![answered.clone(), flaky()]);
    assert_eq!(
        track(&world),
        ["Ship the rollout?", "*One flaky test is fixed", "Terminal"]
    );
    assert!(!has(&world, "asks.more"));

    world.gesture(|app| app.press("mod+enter"));
    assert_eq!(world.daemon.sent_of("ask_dismiss").len(), 1);
    let dismissed = replied(flaky(), vec![], None);
    update_asks(&mut world, vec![answered, dismissed]);
    assert_eq!(in_the_tile(&world), None, "the agent still owes a turn");
    assert_eq!(
        track(&world),
        ["Ship the rollout?", "One flaky test is fixed", "*Terminal"]
    );
    assert!(sent_ids(&world, "settle_turn").is_empty());

    world.gesture(|app| app.click(Target::key("tile.p0.settle")));
    assert_eq!(sent_ids(&world, "settle_turn"), ["builder"]);
    changes(&mut world, session("builder", "working"));
    orders(&mut world, Some(order(2, &["next"], &[])));
    assert_eq!(shown(&world).last().map(String::as_str), Some("next"));
    world.advance(std::time::Duration::from_secs(10));
    super::asks::rest_but_for_ages(&mut world);
}

#[test]
fn the_last_answer_to_an_agent_at_work_opens_the_next_agent() {
    let agents = vec![asking("working", "a-release", 20), turn("next", 5)];
    let message = with_queue_v2(queue(one_desktop(agents)), vec![release(20)], true);
    let message = in_order(message, &["working", "next"]);
    let world_of = |message: InitialStateMessage| {
        let settings = [("queue_mode_enabled", "true"), ("queue_v2_enabled", "true")];
        World::start(daemon_with(message, vec![release(20)], &settings))
    };
    let mut world = world_of(message);
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    assert_eq!(in_the_tile(&world).as_deref(), Some("Ship the release?"));

    letter(&mut world, "1");
    world.gesture(|app| app.press("mod+enter"));
    assert_eq!(sent_answers(&world).len(), 1);
    assert_eq!(shown(&world).last().map(String::as_str), Some("next"));
    assert!(sent_ids(&world, "settle_turn").is_empty());
}

/// Presses `node` on the builder's track, and returns how opaque the page that leaves and the page
/// that comes are on each frame, once the tile itself has held still on every one of them.
fn turned(world: &mut World, node: &str, leaves: &str, comes: &str) -> [Vec<f32>; 2] {
    let rest = world.rect("tile.p0").map(|at| at as f32);
    let button = format!("tile.p0.track.{node}");
    let rec = world.record(60.0, 0.5, |_, app| app.click(Target::key(&button)));
    let frames = |key: &str| {
        let end = format!("/{key}");
        (rec.tracks
            .iter()
            .filter(move |track| track.path.ends_with(&end)))
        .flat_map(|track| &track.frames)
    };
    for (frame, tile) in frames("tile.p0") {
        let still = tile
            .rect
            .iter()
            .zip(rest)
            .all(|(at, rest)| (at - rest).abs() < 0.01);
        assert!(still && tile.op > 0.99, "{node}, frame {frame}: {tile:?}");
    }
    [leaves, comes].map(|page| {
        let key = format!("tile.p0.page.{page}");
        frames(&key).map(|(_, page)| page.op).collect()
    })
}

#[test]
fn a_tile_stays_still_while_what_it_shows_fades_through_and_a_covered_terminal_is_let_go() {
    let mut world = super::ask_terminals::attaching(waiting_builder(true));
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    let detached = |world: &World| -> Vec<String> {
        let sent = world.daemon.sent_of("detach_session");
        (sent
            .iter()
            .map(|sent| sent["id"].as_str().unwrap().to_owned()))
        .collect()
    };
    click(&mut world, "tile.p0.track.agent");
    let before = detached(&world).len();
    click(&mut world, "tile.p0.track.a-rollout");
    assert_eq!(detached(&world).len(), before, "it fades out as it was");
    world.terminal_text("r-builder");
    assert!(
        !world.runtime_rests_for(std::time::Duration::from_millis(300)),
        "an idle window wakes to let the terminal go"
    );
    world.advance(std::time::Duration::from_secs(1));
    assert_eq!(
        detached(&world)[before..],
        ["r-builder"],
        "and then it rests"
    );

    for (node, leaves, comes) in [
        ("agent", "a-rollout", "agent"),
        ("a-rollout", "agent", "a-rollout"),
        ("a-flaky", "a-rollout", "a-flaky"),
    ] {
        let [left, came] = turned(&mut world, node, leaves, comes);
        assert!(
            left.iter().any(|op| (0.1..0.9).contains(op)),
            "{node}: {left:?}"
        );
        assert!(
            came.iter().any(|op| (0.1..0.9).contains(op)),
            "{node}: {came:?}"
        );
        assert!(came.is_sorted(), "{node}: {came:?}");
    }

    super::asks::open_sheet(&mut world);
    let rec = world.record(60.0, 0.5, |_, app| app.press("escape"));
    assert_eq!(
        in_the_tile(&world).as_deref(),
        Some("One flaky test is fixed")
    );
    let pages = (rec.tracks.iter()).filter(|track| {
        let key = track.path.rsplit('/').next().unwrap_or_default();
        key.starts_with("tile.p0.page.")
    });
    for page in pages {
        let whole = page.frames.iter().all(|(_, page)| page.op > 0.99);
        assert!(whole, "{} fades as the dialog closes", page.path);
    }
}

#[test]
fn an_ask_in_the_tile_has_the_keyboard_until_the_agent_shows_again() {
    let mut world = waiting_builder(true);
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    letter(&mut world, "]");
    assert_eq!(
        in_the_tile(&world).as_deref(),
        Some("One flaky test is fixed")
    );
    letter(&mut world, "x");
    letter(&mut world, "]");
    assert_eq!(in_the_tile(&world), None);
    assert_eq!(typed(&world), 0, "no key reached the agent behind its asks");
    letter(&mut world, "]");
    assert_eq!(typed(&world), 1, "the agent hears the keys it shows with");

    click(&mut world, "tile.p0.track.a-rollout");
    assert_eq!(in_the_tile(&world).as_deref(), Some("Ship the rollout?"));
    letter(&mut world, "1");
    assert!(checked(&world, "asks.q.q1.choice.0"));
    world.gesture(|app| app.press("escape"));
    assert_eq!(in_the_tile(&world), None);
    letter(&mut world, "y");
    assert_eq!(typed(&world), 2);

    click(&mut world, "tile.p0.track.a-rollout");
    world.gesture(|app| app.key(chord(Action::TerminalFocusRight)));
    letter(&mut world, "2");
    assert!(
        checked(&world, "asks.q.q1.choice.0"),
        "the ask lost the keys"
    );
    let focused = world.daemon.sent_of("terminal_focus");
    assert_eq!(
        focused.last().map(|sent| &sent["id"]),
        Some(&"r-next".into())
    );
    assert_eq!(
        in_the_tile(&world).as_deref(),
        Some("Ship the rollout?"),
        "the ask stays in its tile"
    );
}

/// The same questions under several screens of text.
fn under_a_long_read(asked: Ask) -> Ask {
    let read: String = (0..80)
        .map(|n| format!("Paragraph {n} of what the agent found.\n\n"))
        .collect();
    let parts = std::iter::once(prose(&read)).chain(asked.parts).collect();
    Ask { parts, ..asked }
}

fn scrolled(world: &World) -> Option<f32> {
    world.screen().scrolled(Target::key("asks.ask"))
}

fn in_sight(world: &mut World, key: &str) -> bool {
    let [_, top, _, height] = world.rect("asks.ask");
    let [_, y, _, h] = world.rect(key);
    y >= top && y + h <= top + height
}

/// An agent that waits, and after it one that works with a question under several screens of text.
fn a_long_read_next() -> World {
    let agents = vec![turn("stopped", 30), asking("working", "a-release", 20)];
    let asks = vec![under_a_long_read(release(20))];
    let message = with_queue_v2(queue(one_desktop(agents)), asks.clone(), true);
    let message = in_order(message, &["stopped", "working"]);
    let settings = [("queue_mode_enabled", "true"), ("queue_v2_enabled", "true")];
    World::start(daemon_with(message, asks, &settings))
}

#[test]
fn the_next_ask_opens_at_its_top_and_its_question_comes_into_view_with_the_key_that_answers_it() {
    let mut world = a_long_read_next();
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    world.gesture(|app| app.key(chord(Action::SessionSettle)));
    let stopped = session("stopped", "working");
    changes(&mut world, stopped.clone());
    orders(&mut world, Some(order(2, &["working"], &[])));
    let agents = [&stopped, &asking("working", "a-release", 20)];
    super::queue::daemon_shows(&mut world, &agents, "working");
    assert_eq!(said(&world, "asks.ask"), "Ship the release?");
    assert_eq!(scrolled(&world), Some(0.0), "settling opens it at its top");

    world.gesture(|app| app.press("space"));
    world.settle();
    let read_on = scrolled(&world);
    assert!(read_on > Some(0.0), "space reads on");
    assert!(!checked(&world, "asks.q.q1.choice.0"), "space picks unseen");

    world.gesture(|app| app.press("end"));
    world.settle();
    let end = scrolled(&world);
    letter(&mut world, "]");
    world.gesture(|app| app.click(Target::key("tile.p1.track.a-release")));
    assert_eq!(scrolled(&world), end, "where the person had read to");
    assert_eq!(
        focused(&world).as_deref(),
        Some("asks.q.q1.choice.0"),
        "the question in view has the keyboard"
    );
    world.gesture(|app| app.press("home"));
    world.settle();

    letter(&mut world, "2");
    world.settle();
    assert!(checked(&world, "asks.q.q1.choice.1"));
    assert!(in_sight(&mut world, "asks.q.q1.choice.1"));
}

#[test]
fn each_ask_of_an_agent_opens_at_its_top_however_the_user_gets_there() {
    let mut world = waiting_builder(true);
    let asks = [rollout(), flaky()].map(under_a_long_read);
    update_asks(&mut world, asks.to_vec());
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    assert_eq!(in_the_tile(&world).as_deref(), Some("Ship the rollout?"));
    assert_eq!(scrolled(&world), Some(0.0), "the queue's key");

    letter(&mut world, "1");
    world.settle();
    assert!(scrolled(&world) > Some(0.0));
    letter(&mut world, "]");
    assert_eq!(
        in_the_tile(&world).as_deref(),
        Some("One flaky test is fixed")
    );
    assert_eq!(scrolled(&world), Some(0.0), "a step along the track");

    world.gesture(|app| app.press("space"));
    world.settle();
    let left = scrolled(&world);
    assert!(left > Some(0.0), "space reads on in a notice");
    click(&mut world, "tile.p0.track.a-rollout");
    assert!(in_sight(&mut world, "asks.q.q1.choice.0"), "one they began");
    click(&mut world, "tile.p0.track.a-flaky");
    assert_eq!(scrolled(&world), left, "where the person left it");

    click(&mut world, "tile.p0.track.a-rollout");
    update_asks(
        &mut world,
        vec![
            replied(asks[0].clone(), vec![picked("q1", &["Yes"])], None),
            under_a_long_read(Ask {
                id: "a-third".into(),
                ..rollout()
            }),
        ],
    );
    assert_eq!(scrolled(&world), Some(0.0), "after the one that closed");
}

#[test]
fn a_picture_that_arrives_late_leaves_the_ask_at_its_top() {
    let mut world = waiting_builder(true);
    let tall = super::asks::clip(&[[200, 0, 0]], 400, 1600);
    let bytes = tall.len();
    world.daemon.on_file_open(move |_| Ok(tall.clone()));
    let pictured = |asked: Ask, picture: &str| {
        let shows = prose(&format!("How it looks now:\n\n![the edge]({picture})"));
        Ask {
            base_dir: "/tmp/api".into(),
            parts: std::iter::once(shows).chain(asked.parts).collect(),
            ..asked
        }
    };
    let asks = vec![
        pictured(rollout(), "soon.gif"),
        pictured(
            Ask {
                parts: rollout().parts,
                ..flaky()
            },
            "late.gif",
        ),
    ];
    update_asks(&mut world, asks);
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    super::video_player::hold_file_opens(&world);
    letter(&mut world, "]");
    assert_eq!(focused(&world).as_deref(), Some("asks.q.q1.choice.0"));
    let waits = world.daemon.sent_of("file_open").pop().unwrap();
    let before = world.rect("asks.q.q1")[1];

    world.daemon.reply_to(
        &waits,
        serde_json::json!({
            "event": "file_open_result", "success": true,
            "file": {
                "ticket": "ticket-0", "name": "late.gif", "media_type": "image/gif",
                "version": "1", "bytes": bytes, "text": false, "place": {"path": "/tmp/api/late.gif"},
            },
        }),
    );
    world.settle_until("the picture to take its room", |world| {
        world.screen().bounds(Target::key("asks.q.q1")).unwrap()[1] > before as f32
    });
    assert_eq!(scrolled(&world), Some(0.0));
}

#[test]
fn an_ask_with_no_agent_left_opens_at_its_top_in_the_dialog() {
    let asks = vec![under_a_long_read(cache(10))];
    let message = with_queue_v2(queue(one_desktop(vec![])), asks.clone(), true);
    let message = in_order(message, &["a-cache"]);
    let settings = [("queue_mode_enabled", "true"), ("queue_v2_enabled", "true")];
    let mut world = World::start(daemon_with(message, asks, &settings));
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    assert!(dialog_shows(&world, "cache?"));
    assert_eq!(scrolled(&world), Some(0.0));
    world.gesture(|app| app.press("tab"));
    world.settle();
    assert_eq!(focused(&world).as_deref(), Some("asks.q.q1.choice.0"));
    assert!(in_sight(&mut world, "asks.q.q1.choice.0"));
}

#[test]
fn a_command_of_an_ask_in_the_tile_has_the_keyboard_until_the_user_goes_to_another_tile() {
    let mut world = super::ask_terminals::attaching(waiting_builder(true));
    let mut offers = rollout();
    offers.parts.push(prose("```sh\nmake check\n```"));
    offers.commands = Some(vec![AskCommand {
        index: 1,
        ..AskCommand::default()
    }]);
    update_asks(&mut world, vec![offers, flaky()]);
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    letter(&mut world, "t");
    let spawned = super::ask_terminals::spawns(&world);
    let shell = Session {
        agent: "shell".into(),
        ..session(spawned[0]["id"].as_str().unwrap(), "idle")
    };
    super::ask_terminals::bound_to(&mut world, "a-rollout", shell, "r-shell");
    letter(&mut world, "x");
    world.gesture(|app| app.key(chord(Action::TerminalFocusRight)));
    letter(&mut world, "y");
    assert_eq!(super::ask_terminals::typed(&world, "r-shell"), "x");
    let focused = world.daemon.sent_of("terminal_focus");
    assert_eq!(
        focused.last().map(|sent| &sent["id"]),
        Some(&"r-next".into())
    );

    click(&mut world, "asks.panel.tab.0");
    letter(&mut world, "z");
    assert_eq!(
        super::ask_terminals::typed(&world, "r-shell"),
        "xz",
        "pressing the terminal's tab from another tile gives it the keys again"
    );
    world.gesture(|app| app.key(chord(Action::DockAsks)));
    letter(&mut world, "1");
    assert!(checked(&world, "asks.q.q1.choice.0"));
}

#[test]
fn a_chats_ask_stands_where_its_messages_were_and_its_composer_has_the_keyboard_again_after() {
    let mut world = two_chats_with(Daemon::scripted(), |state| {
        let chat_ask = Ask {
            session_id: attn_protocol::SessionID::new("sess-chat"),
            ..rollout()
        };
        with_queue_v2(state, vec![chat_ask], false)
    });
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(
            ["queue_mode_enabled", "queue_v2_enabled"]
                .map(|on| (on.to_owned(), "true".to_owned()))
                .into(),
        ),
        ..SettingsUpdatedMessage::new()
    });
    orders(&mut world, Some(order(1, &["sess-chat"], &[])));
    click(&mut world, "tile.c.track.a-rollout");
    letter(&mut world, "1");
    assert!(checked(&world, "asks.q.q1.choice.0"));
    assert!(!has(&world, COMPOSER), "the chat still shows");

    click(&mut world, "tile.c.track.agent");
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
    assert!(!has(&world, "asks.ask"));
}

#[test]
fn settling_an_agent_with_a_question_open_shows_the_question_and_settles_nothing() {
    let mut world = waiting_builder(true);
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    click(&mut world, "tile.p0.track.agent");
    click(&mut world, "tile.p0.settle");
    assert_eq!(in_the_tile(&world).as_deref(), Some("Ship the rollout?"));
    assert!(sent_ids(&world, "settle_turn").is_empty());
    assert_eq!(
        said(&world, "notice.text"),
        "Answer open questions before settling"
    );
    let [notice, _, width, _] = world.rect("notice.card");
    let [send, ..] = world.rect("asks.send");
    assert!(notice + width <= send, "the notice covers Send");
}

#[test]
fn the_settle_button_says_its_word_and_keys_only_in_its_tooltip() {
    let mut world = waiting_builder(true);
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    click(&mut world, "tile.p0.track.agent");
    assert_eq!(
        super::drawn_words(&world, "tile.p0.settle").as_deref(),
        Some("")
    );

    let [x, y, w, h] = world.rect("tile.p0.settle");
    let button = ((x + w / 2.0) as f32, (y + h / 2.0) as f32);
    world.gesture(|app| app.move_to(button));
    world.advance(std::time::Duration::from_secs(1));
    assert_eq!(
        world.runtime().help_tooltip().map(|(text, _)| text),
        Some(format!("Settle ({})", key_label(Action::SessionSettle)).as_str())
    );
}

#[test]
fn with_queue_v2_off_an_agents_ask_opens_in_the_dialog_over_its_tile() {
    let mut world = waiting_builder(false);
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    assert_eq!(in_the_tile(&world), None);
    assert!(track(&world).is_empty());
    assert!(!has(&world, "tile.p0.settle"));
    letter(&mut world, "x");
    assert_eq!(typed(&world), 1, "the agent has the keyboard");

    world.gesture(|app| app.key(chord(Action::DockAsks)));
    assert!(has(&world, "asks.rail"));
    assert!(dialog_shows(&world, "rollout?"));
}

/// The lists that show the queue.
#[derive(Clone, Copy, Debug)]
pub(super) enum List {
    Sidebar,
    Module,
    Home,
}

impl List {
    pub(super) const ALL: [List; 3] = [List::Sidebar, List::Module, List::Home];

    pub(super) fn opened(self, state: InitialStateMessage) -> World {
        match self {
            List::Sidebar => World::start(Daemon::scripted().state(state)),
            List::Module => {
                let screen = [("sidebar.screen", "sessions/sessions")];
                let state = with_settings(state, &screen);
                let mut world = World::start(Daemon::scripted().state(state));
                super::module_kept_data::keep_data(&world, "sessions");
                world.daemon.emit(super::modules::the_sessions_module());
                world.settle_until("the module draws the list", |world| {
                    !self.rows(world).is_empty()
                });
                world
            }
            List::Home => super::module_sessions_home::opened_with(state, vec![]),
        }
    }

    /// The rows of agents and asks, each with its level in the tree.
    fn rows(self, world: &World) -> Vec<(String, Option<u64>)> {
        let within = match self {
            List::Sidebar => "queue.waiting-well",
            List::Module => "module.sidebar",
            List::Home => "tile.tile-sessions",
        };
        if !has(world, within) {
            return Vec::new();
        }
        (world.screen().descendants(Target::key(within)).into_iter())
            .filter(|node| {
                node.role == "list-item" || (node.role == "button" && node.level.is_some())
            })
            .filter_map(|node| {
                let name = node.name?;
                let name = name.strip_prefix("Open ").unwrap_or(&name);
                let name = name.split(", ").next().unwrap_or(name).to_owned();
                Some((name, node.level))
            })
            .collect()
    }

    fn press(self, world: &mut World, button: &str) {
        let button = Target::role("button").name(button);
        world.gesture(|app| app.click(button));
    }
}

fn folds(state: InitialStateMessage, folded: bool) -> InitialStateMessage {
    let folded = if folded { "true" } else { "false" };
    with_settings(state, &[("queue.fold", folded)])
}

/// A lead at work with two builders that wait, and a planner at rest whose own builder waits; an
/// agent that the Chief started; and an ask with no agent left.
pub(super) fn a_family() -> InitialStateMessage {
    let role = |name: &str, builtin| {
        Some(SessionDelegationRole {
            name: name.into(),
            builtin: Some(builtin),
            ..SessionDelegationRole::default()
        })
    };
    let under = |by: &str, agent: Session| Session {
        delegation_role: role("Builder", BuiltinDelegationRole::Builder),
        dispatcher_session_id: Some(SessionID::new(by)),
        ..agent
    };
    let agents = vec![
        super::queue::crew("chief", "chief", true),
        Session {
            delegation_role: role("Orchestrator", BuiltinDelegationRole::Orchestrator),
            ..session("lead", "working")
        },
        under("lead", turn("api", 10)),
        under("lead", turn("docs", 40)),
        Session {
            delegation_role: role("Pathfinder", BuiltinDelegationRole::Pathfinder),
            ..under("lead", session("planner", "idle"))
        },
        under("planner", turn("search", 20)),
        under("chief", turn("release", 30)),
    ];
    in_order(
        with_queue_v2(queue(one_desktop(agents)), vec![cache(5)], true),
        &["docs", "release", "search", "api", "a-cache"],
    )
}

#[test]
fn expand_shows_what_waits_under_the_agents_that_started_it_and_fold_only_what_waits() {
    for list in List::ALL {
        let mut world = list.opened(a_family());
        let tree = [
            ("lead", Some(1)),
            ("docs", Some(2)),
            ("planner", Some(2)),
            ("search", Some(3)),
            ("api", Some(2)),
            ("release", Some(1)),
            ("Move the build cache?", None),
        ];
        let tree = tree.map(|(name, level)| (name.to_owned(), level));
        let rows = list.rows(&world);
        assert_eq!(rows[..tree.len()], tree, "{list:?}");
        for above in ["lead", "planner"] {
            let shown = rows.iter().filter(|(name, _)| name == above).count();
            assert_eq!(shown, 1, "{list:?} shows {above} once: {rows:?}");
        }
        let words = super::drawn_words(
            &world,
            match list {
                List::Home => "tile.tile-sessions",
                List::Sidebar => "sidebar",
                List::Module => "module.sidebar",
            },
        )
        .unwrap_or_default();
        for said in ["working", "idle", "from chief"] {
            assert!(words.contains(said), "{list:?}: {said:?} in {words}");
        }

        list.press(&mut world, "Show only waiting agents");
        let asked = world.daemon.sent_of("set_setting").pop().unwrap();
        assert_eq!(
            (&asked["key"], &asked["value"]),
            (&"queue.fold".into(), &"true".into())
        );
        let screen = [("sidebar.screen", "sessions/sessions")];
        let folded = match list {
            List::Module => with_settings(folds(a_family(), true), &screen),
            List::Sidebar | List::Home => folds(a_family(), true),
        };
        world.daemon.emit(SettingsUpdatedMessage {
            settings: folded.settings,
            ..SettingsUpdatedMessage::default()
        });
        let order = ["docs", "release", "search", "api", "Move the build cache?"];
        world.settle();
        let rows = list.rows(&world);
        let order = order.map(|name| (name.to_owned(), None));
        assert_eq!(rows[..order.len()], order, "{list:?}");
    }
}

#[test]
fn a_run_of_agents_at_rest_opens_in_place_and_closes_from_any_of_its_lines() {
    let under = |by: &str, agent: Session| Session {
        dispatcher_session_id: Some(SessionID::new(by)),
        ..agent
    };
    let agents = || {
        vec![
            session("plan", "working"),
            under("plan", session("study", "idle")),
            under("study", session("lead", "working")),
            under("lead", turn("build", 10)),
        ]
    };
    for list in List::ALL {
        let message = with_queue_v2(queue(one_desktop(agents())), vec![], true);
        let mut world = list.opened(in_order(message, &["build"]));
        let first = |world: &World, rows: usize| {
            let mut shown = list.rows(world);
            shown.truncate(rows);
            shown
        };
        let at = |rows: &[(&str, u64)]| -> Vec<(String, Option<u64>)> {
            let row = |(name, level): &(&str, u64)| ((*name).to_owned(), Some(*level));
            rows.iter().map(row).collect()
        };
        let closed = at(&[("lead", 1), ("build", 2)]);
        let open = at(&[("plan", 1), ("study", 1), ("lead", 1), ("build", 2)]);
        let opened = |world: &World, line: &str| {
            let node = world.screen().get(Target::role("button").name(line));
            (node.is("expanded"), node.is("collapsed"))
        };
        assert_eq!(first(&world, 2), closed, "{list:?}");
        assert_eq!(
            opened(&world, "lead, 2 more agents"),
            (false, true),
            "{list:?}"
        );

        list.press(&mut world, "lead, 2 more agents");
        assert_eq!(first(&world, 4), open, "{list:?}");
        assert_eq!(
            opened(&world, "study, 2 more agents"),
            (true, false),
            "{list:?}"
        );

        list.press(&mut world, "study, 2 more agents");
        assert_eq!(first(&world, 2), closed, "{list:?}");
        assert!(shown(&world).is_empty(), "{list:?} opened an agent");

        if matches!(list, List::Home) {
            world.gesture(|app| app.key(chord(Action::DesktopSelect1)));
        } else {
            click(&mut world, "queue.agents-toggle");
            world.gesture(|app| app.key(plain(rune::Key::Down)));
        }
        let mut press = |key| world.gesture(|app| app.key(plain(key)));
        press(rune::Key::Enter);
        press(rune::Key::Up);
        press(rune::Key::Enter);
        assert_eq!(first(&world, 2), closed, "{list:?} from the keyboard");
        world.gesture(|app| app.key(plain(rune::Key::Enter)));
        assert_eq!(
            first(&world, 4),
            open,
            "{list:?} from the line that closed it"
        );
        assert!(shown(&world).is_empty(), "{list:?} opened an agent");
    }
}

#[test]
fn without_the_queue_the_desktop_list_keeps_its_order_and_indents_what_an_agent_started() {
    let listed = |v2: &str| {
        let settings = [("queue_mode_enabled", "false"), ("queue_v2_enabled", v2)];
        let state = with_settings(a_family(), &settings);
        let world = World::start(Daemon::scripted().state(state));
        ["lead", "api", "docs", "planner", "search", "release"].map(|id| {
            let row = Target::key(format!("sidebar.session.{id}"));
            let [_, y, ..] = world.screen().bounds(row.clone()).unwrap();
            let level = world.screen().get(row).level;
            (id, y as i32, level)
        })
    };
    let (today, tree) = (listed("false"), listed("true"));
    assert_eq!(today.map(|(.., level)| level), [None; 6]);
    assert_eq!(
        tree.map(|(.., level)| level),
        [None, Some(2), Some(2), Some(2), Some(3), None]
    );
    assert_eq!(today.map(|(_, y, _)| y), tree.map(|(_, y, _)| y));
}

/// The cases of home's order that every app shows alike.
#[derive(serde::Deserialize)]
struct Cases {
    cases: Vec<Case>,
}

#[derive(serde::Deserialize)]
struct Case {
    case: String,
    agents: BTreeMap<String, CaseAgent>,
    #[serde(default)]
    pinned: Vec<String>,
    steps: Vec<Step>,
}

#[derive(serde::Deserialize)]
struct CaseAgent {
    title: String,
    started_by: Option<String>,
}

#[derive(serde::Deserialize)]
struct Step {
    say: String,
    waiting: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    priority: Vec<String>,
    on_screen: Option<String>,
    #[serde(default)]
    offline: Vec<String>,
    order: Vec<String>,
    next: Vec<Option<String>>,
    rows: Vec<(u64, CaseRow)>,
}

/// A row of the tree: an agent that waits, or a run of agents that do not.
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum CaseRow {
    Waits(String),
    Run(Vec<String>),
}

impl Case {
    fn agents(&self, step: &Step) -> Vec<Session> {
        let agent = |(id, about): (&String, &CaseAgent)| {
            let waits = step.waiting.get(id).and_then(|since| since.iter().min());
            Session {
                label: about.title.clone(),
                dispatcher_session_id: about.started_by.as_deref().map(SessionID::new),
                priority: step.priority.contains(id).then_some(true),
                chief_of_staff: self.pinned.contains(id).then_some(true),
                turn_owed: waits.map(|_| true),
                turn_opened_at: waits.map(|at| format!("2026-01-01T{at}:00Z")),
                ..session(
                    id,
                    if waits.is_some() {
                        "waiting_input"
                    } else {
                        "working"
                    },
                )
            }
        };
        self.agents.iter().map(agent).collect()
    }

    fn titles(&self, step: &Step) -> Vec<&str> {
        (step.order.iter())
            .map(|id| self.agents[id].title.as_str())
            .collect()
    }
}

impl Case {
    /// The rows that show `step`: what waits in the home's order when `folded`, else the tree, with
    /// the last agent of each run on its line.
    fn rows(&self, step: &Step, folded: bool) -> Vec<(String, Option<u64>)> {
        if folded {
            let waits = self.titles(step).into_iter();
            return waits.map(|title| (title.to_owned(), None)).collect();
        }
        let shown = |(level, row): &(u64, CaseRow)| {
            let id = match row {
                CaseRow::Waits(id) => id,
                CaseRow::Run(run) => run.last().unwrap(),
            };
            (self.agents[id].title.clone(), Some(*level))
        };
        step.rows.iter().map(shown).collect()
    }
}

impl Step {
    fn order(&self, revision: i64) -> QueueOrder {
        let places: Vec<&str> = self.order.iter().map(String::as_str).collect();
        let next: Vec<Option<&str>> = self.next.iter().map(Option::as_deref).collect();
        order(revision, &places, &next)
    }
}

#[test]
fn every_case_of_homes_order_lists_opens_and_goes_on_as_home_says_folded_and_expanded() {
    for folded in [true, false] {
        every_case_goes_as_home_says(List::Sidebar, folded);
    }
}

#[test]
fn the_sessions_screen_lists_opens_and_goes_on_as_home_says_folded_and_expanded() {
    for folded in [true, false] {
        every_case_goes_as_home_says(List::Module, folded);
    }
}

#[test]
fn homes_sessions_screen_lists_what_waits_as_home_says_folded_and_expanded() {
    for folded in [true, false] {
        every_case_goes_as_home_says(List::Home, folded);
    }
}

fn every_case_goes_as_home_says(list: List, folded: bool) {
    let cases: Cases = serde_json::from_str(include_str!(
        "../../../../../rust/attn-session-monitor/testdata/queue_order.json"
    ))
    .unwrap();
    for case in cases.cases {
        let first = &case.steps[0];
        if !first.offline.is_empty() {
            continue;
        }
        let mut state = with_queue_v2(queue(one_desktop(case.agents(first))), vec![], true);
        state.queue_order = Some(first.order(1));
        let mut world = list.opened(folds(state, folded));
        let goes_on = !matches!(list, List::Home);
        if goes_on {
            world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
            let head = first.order.first().cloned();
            assert_eq!(shown(&world).pop(), head, "{}: Jump", case.case);
        }

        for (at, step) in case.steps.iter().enumerate() {
            let at_step = format!("{}: {}", case.case, step.say);
            let agents = case.agents(step);
            if at > 0 {
                for agent in &agents {
                    changes(&mut world, agent.clone());
                }
                orders(&mut world, Some(step.order(at as i64 + 1)));
            }
            let (mut rows, expected) = (list.rows(&world), case.rows(step, folded));
            if !matches!(list, List::Sidebar) {
                rows.truncate(expected.len());
            }
            assert_eq!(rows, expected, "{at_step}, {list:?}");
            if !goes_on {
                continue;
            }
            let left = (at.checked_sub(1).map(|at| &case.steps[at]))
                .and_then(|before| {
                    before
                        .on_screen
                        .as_ref()
                        .filter(|id| before.order.contains(id))
                })
                .filter(|id| !step.order.contains(id));
            let goes_to = (case.steps.get(at + 1)).and_then(|after| after.on_screen.as_ref());
            if left.is_some() && goes_to.is_some() && goes_to != left {
                assert_eq!(shown(&world).last(), goes_to, "{at_step}");
            }
            if let Some(on_screen) = &step.on_screen {
                let agents: Vec<&Session> = agents.iter().collect();
                super::queue::daemon_shows(&mut world, &agents, on_screen);
            }
        }
    }
}

#[test]
fn a_run_that_owes_a_turn_waits_in_its_own_queue_until_it_asks_something() {
    let first = turn("first", 30);
    let run = Session {
        automations_queue: Some(true),
        ..turn("run", 20)
    };
    let asks = Session {
        automations_queue: Some(true),
        ..asking("run", "a-release", 20)
    };
    for list in [List::Sidebar, List::Module] {
        let agents = vec![first.clone(), run.clone(), turn("second", 10)];
        let message = with_queue_v2(queue(one_desktop(agents)), vec![], true);
        let mut world = list.opened(in_order(message, &["first", "run", "second"]));
        let first_two = |world: &World| -> Vec<String> {
            let rows = list.rows(world).into_iter().map(|(row, _)| row);
            rows.take(2).collect()
        };
        assert_eq!(first_two(&world), ["first", "second"], "{list:?}");

        world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
        super::queue::daemon_shows(&mut world, &[&first], "first");
        changes(&mut world, session("first", "idle"));
        orders(&mut world, Some(order(2, &["run", "second"], &[])));
        assert_eq!(
            shown(&world).last().map(String::as_str),
            Some("second"),
            "{list:?}"
        );

        update_asks(&mut world, vec![release(20)]);
        changes(&mut world, asks.clone());
        orders(&mut world, Some(order(3, &["run", "second"], &[])));
        assert_eq!(first_two(&world), ["run", "second"], "{list:?}");
    }
}

#[test]
fn an_older_order_of_home_changes_nothing_and_its_end_brings_back_todays_order() {
    let agents = vec![turn("late", 5), turn("early", 30)];
    let state = with_queue_v2(queue(one_desktop(agents)), vec![], true);
    let mut world = World::start(Daemon::scripted().state(in_order(state, &["late", "early"])));
    let listed = |world: &World| places(world, "queue.waiting-well");
    assert_eq!(listed(&world), ["late", "early"]);
    orders(&mut world, Some(order(0, &["early", "late"], &[])));
    assert_eq!(listed(&world), ["late", "early"]);
    orders(&mut world, None);
    assert_eq!(listed(&world), ["early", "late"]);
}
