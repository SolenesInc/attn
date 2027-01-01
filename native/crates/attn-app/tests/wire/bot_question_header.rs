//! A bot's open question at the top of its chat, and the press that brings the user to its card.

use std::time::Duration;

use attn_protocol::{
    Ask, AutomationState, AutomationStatesMessage, Desktop, InitialStateMessage, Profile,
    ProfileID, Session, SessionsUpdatedMessage,
};
use attn_testkit::{Answer, Daemon, Target, World, message};
use serde_json::{Value, json};

use super::asks::{ask, click, has, name, open_sheet, picked, question, replied, update_asks};
use super::bots::{
    arrangement, bot, bot_desktop, bot_session, routine_chat, the_bots_module, with_bots,
};
use super::sidebar::session;

const HEADER: &str = "tile.p-bot.ask";
const CHAT: &str = "tile.p-bot.chat";

fn asked(id: &str, session: &str, subject: &str, minutes_ago: i64) -> Ask {
    let which = question("q1", "one", subject, &["Yes", "No"]);
    ask(id, session, subject, minutes_ago, vec![which])
}

fn blurry() -> Ask {
    asked("a-photos", "s-worker", "Delete the blurry photos?", 30)
}

fn dinner() -> Ask {
    asked("a-dinner", "s-ledger", "Is 19:30 fine for dinner?", 20)
}

fn rent() -> Ask {
    asked("a-rent", "s-rent", "Pay the rent today?", 10)
}

pub(super) fn card(ask: &Ask, entry: i64) -> Value {
    json!({"_tag": "card", "id": format!("card/ask/{}", ask.id), "entry": entry, "module": "bots",
           "screen": "question", "subject": {"ask": ask.id}, "text": format!("Asked you: {}", ask.subject)})
}

fn row_of(ask: &Ask) -> String {
    format!("chat.s-ledger.card/ask/{}", ask.id)
}

fn talk(from: i64, rounds: i64) -> Vec<Value> {
    (from..from + 2 * rounds)
        .map(|entry| match entry % 2 {
            0 => json!({"_tag": "user", "id": format!("m{entry}"), "entry": entry, "text": "And after that?"}),
            _ => json!({"_tag": "assistant", "id": format!("m{entry}"), "entry": entry, "text": "Nothing that needs you."}),
        })
        .collect()
}

fn deliver(world: &mut World, rows: Vec<Value>, before: Option<i64>) {
    let mut timeline = json!({"conversation": "c1", "rows": rows,
        "state": {"status": "idle", "tokens": 0}});
    if let Some(before) = before {
        timeline["before"] = json!(before);
    }
    world.daemon.deliver(
        "wire-client/s-ledger",
        1,
        true,
        &json!([{"_tag": "timeline", "timeline": timeline}]),
    );
    world.settle();
}

/// The sessions of two bots, with the chat of a routine of the first one while it has a `name`.
fn sessions(name: Option<&str>) -> Vec<Session> {
    let worker = Session {
        worker_of: Some("ledger".into()),
        hidden: Some(true),
        ..session("s-worker", "waiting_input")
    };
    let pikes = Session {
        worker_of: Some("pike".into()),
        hidden: Some(true),
        ..session("s-other", "waiting_input")
    };
    let routine = name.map(|name| routine_chat("s-rent", 7, name, "waiting_input"));
    let ledger = bot_session("s-ledger", "ledger", "Ledger", "idle");
    [ledger, worker, pikes].into_iter().chain(routine).collect()
}

fn start(daemon: Daemon, asks: Vec<Ask>) -> World {
    let mut world = with_view(
        daemon,
        asks,
        bot_desktop("s-ledger", "Ledger", &[], 1),
        "work/desktop_1",
    );
    world.open_desktop();
    world
}

fn at_home(daemon: Daemon, asks: Vec<Ask>, desktop: Desktop) -> World {
    with_view(daemon, asks, desktop, "work/home")
}

#[test]
fn the_picture_in_the_header_shows_the_bot_and_what_runs_for_it_at_work() {
    let mut world = start(Daemon::scripted(), vec![]);
    let at_rest = sessions(Some("Rent check"));
    let header = |world: &mut World, id: &str, state: &str| {
        let mut sessions = at_rest.clone();
        let named = sessions.iter_mut().find(|s| s.id.as_str() == id);
        named.expect("a session of the bot").state = attn_protocol::SessionState::from_wire(state);
        world.daemon.emit(SessionsUpdatedMessage {
            sessions: Some(sessions),
            ..SessionsUpdatedMessage::new()
        });
        world.settle();
        let picture = world.screen().find(Target::key("tile.p-bot.state"));
        let picture = picture.expect("the bot's picture");
        let behind = picture
            .name
            .unwrap_or_default()
            .ends_with("working in the background");
        (picture.value.expect("the bot's state"), behind)
    };
    let idle = ("idle".to_owned(), false);
    assert_eq!(header(&mut world, "s-worker", "idle"), idle);
    let behind = ("idle".to_owned(), true);
    assert_eq!(header(&mut world, "s-worker", "working"), behind);
    assert_eq!(header(&mut world, "s-rent", "working"), behind);
    assert_eq!(header(&mut world, "s-other", "working"), idle);
    let busy = ("working".to_owned(), false);
    assert_eq!(header(&mut world, "s-ledger", "working"), busy);
    assert_eq!(header(&mut world, "s-ledger", "idle"), idle);
    assert!(world.runtime_is_at_rest(), "nothing moves once all is done");
}

fn with_view(daemon: Daemon, asks: Vec<Ask>, desktop: Desktop, current: &str) -> World {
    let home = Desktop {
        id: "work/home".into(),
        profile_id: ProfileID::new("work"),
        kind: attn_protocol::DesktopKind::Home,
        order_key: "0".into(),
        tree_json: json!({
            "type": "tile",
            "tile_id": "tile-module-sessions-home",
            "tile_kind": "module",
            "tile_params": json!({"module": "sessions", "screen": "home"}).to_string(),
        })
        .to_string(),
        active_pane_id: "tile-module-sessions-home".into(),
        revision: 1,
        ..Desktop::default()
    };
    let has_ledger = desktop
        .panes
        .iter()
        .any(|p| p.session_id.as_str() == "s-ledger");
    let desktops_for_show = vec![home.clone(), desktop.clone()];
    let desktop_id_for_show = desktop.id.clone();
    let state = with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: current.into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![home, desktop]),
            sessions: Some(sessions(Some("Rent check"))),
            bots: Some(vec![
                bot("ledger", "Ledger", "s-ledger"),
                bot("pike", "Pike", "s-pike"),
            ]),
            asks: Some(asks),
            ..InitialStateMessage::new()
        },
        true,
    );
    if has_ledger {
        daemon.on("desktop_show_session", move |r| {
            vec![
                message(attn_protocol::ProfileArrangementChangedMessage {
                    profile: Profile {
                        id: ProfileID::new("work"),
                        name: "Work".into(),
                        current_desktop_id: desktop_id_for_show.clone(),
                        ..Profile::default()
                    },
                    desktops: desktops_for_show.clone(),
                    ..attn_protocol::ProfileArrangementChangedMessage::new()
                }),
                json!({
                    "event": "profile_action_result",
                    "request_id": r["request_id"],
                    "action": "desktop_show_session",
                    "success": true,
                }),
            ]
        });
    }
    daemon.on("automation_states_get", |_| {
        message(AutomationStatesMessage {
            profile_id: ProfileID::new("work"),
            automations: vec![AutomationState {
                id: 7,
                name: "Rent check".into(),
                enabled: true,
                bot: Some("ledger".into()),
                session: Some(attn_protocol::SessionID::new("s-rent")),
                ..AutomationState::default()
            }],
            ..AutomationStatesMessage::new()
        })
    });
    let mut world = World::start_sized(daemon.state(state), (1100.0, 700.0));
    world
        .daemon
        .emit(super::module_kept_data::every_module(vec![
            the_bots_module(),
            super::module_sessions_home::the_home_screen(),
        ]));
    world.settle();
    world
}

/// The desktop with another agent on it in place of the bot's chat.
fn without_the_chat() -> Desktop {
    bot_desktop("s-other", "Other", &[], 1)
}

fn long_chat(ask: &Ask) -> Vec<Value> {
    let mut rows = talk(1, 20);
    rows.push(card(ask, 41));
    rows.extend(talk(42, 40));
    rows
}

fn in_sight(world: &mut World, ask: &Ask) -> bool {
    if !has(world, &row_of(ask)) {
        return false;
    }
    let [_, top, _, height] = world.rect(CHAT);
    let [_, y, _, h] = world.rect(&row_of(ask));
    y >= top && y + h <= top + height
}

fn lit(world: &mut World, ask: &Ask) -> bool {
    let light = json!({"target": {"key": format!("{}.lit", row_of(ask))}});
    world
        .automate("find", light)
        .is_ok_and(|found| !found.is_null())
}

#[test]
fn the_header_of_a_bots_chat_shows_the_oldest_open_question_and_counts_the_others() {
    let other = asked("a-other", "s-other", "Is this Pike's?", 40);
    let mut world = start(
        Daemon::scripted(),
        vec![dinner(), rent(), other.clone(), blurry()],
    );
    assert_eq!(
        name(&world, HEADER),
        "Open ask: Delete the blurry photos?, and 2 more"
    );
    let [x, y, w, h] = world.rect(HEADER);
    let middle = ((x + w / 2.0) as f32, (y + h / 2.0) as f32);
    world.gesture(|app| app.move_to(middle));
    world.advance(Duration::from_millis(300));
    for ask in [blurry(), dinner(), rent()] {
        assert!(
            has(&world, &format!("asks.preview.{}", ask.id)),
            "the pointer over the question previews {}",
            ask.subject
        );
    }
    assert!(!has(&world, "asks.preview.a-other"));

    update_asks(&mut world, vec![dinner(), rent(), other.clone()]);
    assert_eq!(
        name(&world, HEADER),
        "Open ask: Is 19:30 fine for dinner?, and 1 more"
    );
    update_asks(&mut world, vec![rent(), other.clone()]);
    assert_eq!(name(&world, HEADER), "Open ask: Pay the rent today?");
    update_asks(&mut world, vec![other]);
    assert!(!has(&world, HEADER));
}

#[test]
fn a_press_on_a_bots_question_brings_its_card_into_sight_and_lights_its_border_for_a_moment() {
    let mut world = start(Daemon::scripted(), vec![blurry(), dinner()]);
    let mut rows = talk(1, 20);
    rows.push(card(&blurry(), 41));
    rows.extend(talk(42, 40));
    rows.push(card(&dinner(), 122));
    deliver(&mut world, rows, None);
    assert!(
        !in_sight(&mut world, &blurry()),
        "the chat opens at its end"
    );
    assert!(in_sight(&mut world, &dinner()));

    click(&mut world, HEADER);
    world.settle();
    assert!(in_sight(&mut world, &blurry()));
    let above = world.rect(&row_of(&blurry()))[1] - world.rect(CHAT)[1];
    assert!((above - 24.0).abs() < 1.0, "{above} points above the card");
    assert!(lit(&mut world, &blurry()));
    assert!(!has(&world, "asks.subject"));
    world.advance(Duration::from_secs(3));
    assert!(!lit(&mut world, &blurry()));

    let before = world.rect(&row_of(&blurry()));
    click(&mut world, HEADER);
    world.settle();
    assert!(lit(&mut world, &blurry()), "a card in sight lights up too");
    assert_eq!(world.rect(&row_of(&blurry())), before);

    update_asks(&mut world, vec![dinner()]);
    click(&mut world, HEADER);
    world.settle();
    assert!(in_sight(&mut world, &dinner()));
    assert!(lit(&mut world, &dinner()));
}

#[test]
fn a_press_before_the_chat_has_read_back_to_the_card_goes_to_it_once_it_has() {
    let daemon = Daemon::scripted();
    let mut older = talk(1, 5);
    older.push(card(&blurry(), 11));
    older.extend(talk(12, 40));
    let older = json!({"rows": older});
    daemon.answer_in_turn("chat_rows", [Answer::Hold]);
    let mut world = start(daemon, vec![blurry()]);
    deliver(&mut world, talk(92, 30), Some(91));

    click(&mut world, HEADER);
    world.settle();
    assert!(!in_sight(&mut world, &blurry()));
    assert!(!has(&world, "asks.subject"));

    let read = world.daemon.sent_of("chat_rows")[0].clone();
    world.daemon.reply_rows(&read, &older);
    world.settle();
    assert!(in_sight(&mut world, &blurry()));
    assert!(lit(&mut world, &blurry()));
}

#[test]
fn a_press_on_a_bots_question_that_has_no_card_opens_it_in_the_asks_panel() {
    let mut world = start(Daemon::scripted(), vec![blurry()]);
    deliver(&mut world, talk(1, 5), None);
    click(&mut world, HEADER);
    world.settle();
    assert_eq!(name(&world, "asks.subject"), "Delete the blurry photos?");
}

#[test]
fn a_press_on_the_question_of_an_agent_that_is_no_bot_opens_the_asks_panel() {
    let mut desktop = bot_desktop("s-ledger", "Ledger", &[], 1);
    desktop.panes[0].session_id = attn_protocol::SessionID::new("s-plain");
    let plain = Session {
        bot: None,
        ..bot_session("s-plain", "", "Plain", "idle")
    };
    let state = with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/desktop_1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![desktop]),
            sessions: Some(vec![plain]),
            asks: Some(vec![asked("a-plain", "s-plain", "Which store?", 5)]),
            ..InitialStateMessage::new()
        },
        true,
    );
    let mut world = World::start_sized(Daemon::scripted().state(state), (1100.0, 700.0));
    world.open_desktop();
    assert_eq!(name(&world, HEADER), "Open ask: Which store?");
    click(&mut world, HEADER);
    world.settle();
    assert_eq!(name(&world, "asks.subject"), "Which store?");
}

#[test]
fn the_card_of_a_routines_question_names_the_routine_and_follows_its_name() {
    let titled = |id: &str, session: &str| Ask {
        subject: "Rent for January".into(),
        ..asked(id, session, "Pay it today?", 10)
    };
    let routines = titled("a-routine", "s-rent");
    let bots = titled("a-bot", "s-ledger");
    let mut world = start(
        Daemon::scripted(),
        vec![routines.clone(), rent(), bots.clone(), dinner()],
    );
    let cards = [&routines, &rent(), &bots, &dinner()];
    let rows = (1..).zip(cards).map(|(entry, ask)| card(ask, entry));
    deliver(&mut world, rows.collect(), None);
    let lines = |world: &World| {
        cards.map(|ask| {
            (world
                .screen()
                .descendants(Target::key(row_of(ask)))
                .into_iter())
            .find(|node| node.key.as_deref() == Some("asks.subject"))
            .and_then(|node| node.name)
        })
    };
    let own = Some("Rent for January".to_owned());
    world.settle_until("the cards draw", |world| lines(world)[2].is_some());

    let named = |name: &str| {
        let with_subject = Some(format!("{name} · Rent for January"));
        [with_subject, Some(name.to_owned()), own.clone(), None]
    };
    assert_eq!(lines(&world), named("Rent check"));

    let update = |world: &mut World, name: Option<&str>| {
        world.daemon.emit(SessionsUpdatedMessage {
            sessions: Some(sessions(name)),
            ..SessionsUpdatedMessage::new()
        });
        world.settle();
    };
    update(&mut world, Some("Rent and bills"));
    assert_eq!(lines(&world), named("Rent and bills"));

    update(&mut world, None);
    assert_eq!(lines(&world), [own.clone(), None, own, None]);
}

#[test]
fn a_larger_card_of_a_routines_question_has_the_routines_name_above_its_title_in_the_chat_only() {
    let two = |id: &str, session: &str| {
        let mut ask = asked(id, session, "Rent for January", 10);
        ask.parts
            .push(question("q2", "one", "Which account?", &["Joint", "Mine"]));
        ask
    };
    let (routines, bots) = (two("a-routine", "s-rent"), two("a-bot", "s-ledger"));
    let mut world = start(Daemon::scripted(), vec![routines.clone(), bots.clone()]);
    let rows = vec![card(&routines, 1), card(&bots, 2)];
    deliver(&mut world, rows, None);
    let opening = |world: &World, ask: &Ask| -> Vec<String> {
        (world
            .screen()
            .descendants(Target::key(row_of(ask)))
            .into_iter())
        .filter(|node| {
            let key = node.key.as_deref().unwrap_or_default();
            key.ends_with("asks.routine") || key.ends_with("asks.subject")
        })
        .filter_map(|node| node.name)
        .collect()
    };
    let title = "Rent for January".to_owned();
    world.settle_until("the cards draw", |world| !opening(world, &bots).is_empty());
    let named = ["Rent check".to_owned(), title.clone()];
    assert_eq!(opening(&world, &routines), named);
    assert_eq!(opening(&world, &bots), [title]);

    let answers = vec![picked("q1", &["Yes"]), picked("q2", &["Joint"])];
    let answered = replied(routines.clone(), answers, None);
    update_asks(&mut world, vec![answered, bots]);
    assert_eq!(opening(&world, &routines), named);

    update_asks(&mut world, vec![routines]);
    open_sheet(&mut world);
    world.settle();
    assert_eq!(name(&world, "asks.subject"), "Rent for January");
    assert!(!has(&world, "asks.routine"));
}

#[test]
fn a_press_on_home_opens_the_chat_of_the_bot_that_brought_the_question_at_its_card() {
    for ask in [dinner(), blurry(), rent()] {
        let desktop = bot_desktop("s-ledger", "Ledger", &[], 1);
        let mut world = at_home(Daemon::scripted(), vec![ask.clone()], desktop);
        click(&mut world, &format!("ask.{}", ask.id));
        deliver(&mut world, long_chat(&ask), None);
        assert!(!has(&world, "asks.sheet"), "{}", ask.subject);
        assert!(in_sight(&mut world, &ask), "{}", ask.subject);
        assert!(lit(&mut world, &ask), "{}", ask.subject);
    }
}

#[test]
fn a_press_on_a_bots_question_opens_its_chat_when_that_was_closed() {
    let mut world = at_home(Daemon::scripted(), vec![blurry()], without_the_chat());
    click(&mut world, "ask.a-photos");
    let shown = world.daemon.sent_of("desktop_show_session");
    assert_eq!(shown.last().unwrap()["session_id"], "s-ledger");
    assert!(!has(&world, "asks.sheet"));

    let opened = arrangement(bot_desktop("s-ledger", "Ledger", &[], 2));
    world.daemon.emit(opened);
    world.settle();
    deliver(&mut world, long_chat(&blurry()), None);
    assert!(in_sight(&mut world, &blurry()));
    assert!(lit(&mut world, &blurry()));
}

#[test]
fn a_press_on_home_on_the_question_of_an_agent_that_is_no_bot_opens_the_asks_panel() {
    let plain = asked("a-plain", "s-plain", "Which store?", 5);
    let mut world = at_home(Daemon::scripted(), vec![plain], without_the_chat());
    click(&mut world, "ask.a-plain");
    assert_eq!(name(&world, "asks.subject"), "Which store?");
    assert!(world.daemon.sent_of("desktop_show_session").is_empty());
}

#[test]
fn a_press_on_home_goes_to_the_card_in_the_window_that_the_bots_chat_popped_out_to() {
    let mut desktop = without_the_chat();
    let mut chat: Value = serde_json::from_str(&desktop.tree_json).unwrap();
    chat["window"] = json!({"x": 60.0, "y": 60.0, "width": 900.0, "height": 700.0});
    desktop.tree_json = chat.to_string();
    desktop.panes[0].session_id = attn_protocol::SessionID::new("s-ledger");
    let mut world = at_home(Daemon::scripted(), vec![blurry()], desktop);
    let window = world.tile_windows()[0].key.clone();
    deliver(&mut world, long_chat(&blurry()), None);
    let shows_the_card = |world: &World| {
        let row = Target::key(row_of(&blurry()));
        world.tile_screen(&window).find(row).is_some()
    };
    assert!(!shows_the_card(&world), "the chat opens at its end");
    click(&mut world, "ask.a-photos");
    assert!(shows_the_card(&world));
    assert_eq!(
        world.keyboard_window(),
        Some(&*window),
        "the chat's window comes to the front"
    );
    assert!(!has(&world, "asks.sheet"));
}
