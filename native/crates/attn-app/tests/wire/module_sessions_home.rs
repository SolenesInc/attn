use std::collections::BTreeMap;

use attn_app::Action;
use attn_protocol::{
    ActorView, GardenSeedsUpdatedMessage, InitialStateMessage, ModuleScreen, ModuleSourceEvent,
    OpenSeedResultMessage, PartyView, ProfileArrangementChangedMessage, ProfileID, Seed,
    SeedContinuation, SeedWaitCondition, SeedWaitView, Session, SessionStateChangedMessage,
    WakeCheck,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World};
use serde_json::{Value, json};

use super::bots::{bot, bot_session, with_bots};
use super::queue::{ago, changes, one_desktop, queue, snoozed, turn};
use super::sidebar::{chord, session};

const HOME: &str = include_str!("../../../../../internal/modules/builtin/sessions/home.luau");
const BANDS: &str =
    include_str!("../../../../../internal/modules/builtin/sessions/home_bands.luau");
const RULES: &str = include_str!("../../../../../internal/modules/builtin/sessions/rules.luau");
const TREE: &str = include_str!("../../../../../internal/modules/builtin/sessions/tree.luau");
const TILE: &str = "tile.tile-sessions";

pub(super) fn the_home_screen() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "sessions".into(),
        title: "Sessions".into(),
        profile_id: ProfileID::new("work"),
        version: 0,
        built_in: Some(true),
        files: BTreeMap::from([
            ("home.luau".to_owned(), HOME.to_owned()),
            ("home_bands.luau".to_owned(), BANDS.to_owned()),
            ("rules.luau".to_owned(), RULES.to_owned()),
            ("tree.luau".to_owned(), TREE.to_owned()),
        ]),
        screens: vec![ModuleScreen {
            name: "home".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("home.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

pub(super) fn waiting(id: &str, title: &str, next: &str, deadline_in: i64) -> Seed {
    Seed {
        status: "growing".into(),
        claimed: true,
        tender: Some(PartyView {
            name: "Trellis".into(),
            r#ref: attn_protocol::PartyRef::new("member:trellis"),
            session_id: None,
        }),
        wait: Some(SeedWaitView {
            note: next.into(),
            deadline: ago(-deadline_in),
            set_at: ago(60),
            set_by: ActorView {
                name: "the user".into(),
                r#ref: attn_protocol::ActorRef::new("user"),
            },
            wakes: attn_protocol::SeedWaitWakes::Member,
            ..SeedWaitView::default()
        }),
        ..super::garden::seed(id, title)
    }
}

/// A wait whose wake is at risk and whose session cannot be resumed.
pub(super) fn troubled(id: &str, title: &str) -> Seed {
    let mut seed = waiting(id, title, "Rotate the keys", 180);
    let wait = seed.wait.as_mut().expect("a waiting seed waits");
    wait.conditions = vec![SeedWaitCondition {
        kind: attn_protocol::SeedWaitConditionKind::SeedCloses,
        target: "s-rollout".into(),
    }];
    wait.check = Some(WakeCheck {
        state: attn_protocol::WakeCheckState::AtRisk,
        reason: Some("the original directory no longer exists".into()),
    });
    wait.resume_blocked = Some("the conversation is gone".into());
    seed
}

fn garden(seeds: Vec<Seed>) -> GardenSeedsUpdatedMessage {
    GardenSeedsUpdatedMessage {
        profile_id: ProfileID::new("work"),
        total: seeds.len() as i64,
        seeds,
        ..GardenSeedsUpdatedMessage::new()
    }
}

fn opened(sessions: Vec<Session>, seeds: Vec<Seed>) -> World {
    opened_with(queue(one_desktop(sessions)), seeds)
}

pub(super) fn opened_with(mut state: InitialStateMessage, seeds: Vec<Seed>) -> World {
    let settings = state.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("asks_enabled".into(), "true".into());
    let desktop = &mut state.desktops.as_mut().expect("desktops")[0];
    let tile = json!({
        "type": "tile",
        "tile_id": "tile-sessions",
        "tile_kind": "module",
        "tile_params": json!({ "module": "sessions", "screen": "home" }).to_string(),
    });
    desktop.tree_json = row([pane("p0"), tile]).to_string();
    desktop.active_pane_id = "tile-sessions".into();
    let mut world = World::start_sized(Daemon::scripted().state(state), (1600.0, 1200.0));
    world.gesture(|app| app.key(chord(Action::DesktopSelect1)));
    world.daemon.emit(the_home_screen());
    world.daemon.emit(garden(seeds));
    for cmd in ["wake_turn", "seed_wait_end"] {
        world.daemon.on(cmd, move |r| match cmd {
            "wake_turn" => json!({"event": "command_outcome", "request_id": r["request_id"], "outcome": "ok"}),
            _ => json!({"event": "seed_wait_end_result", "request_id": r["request_id"], "success": true}),
        });
    }
    world.settle();
    world
}

fn words(world: &World) -> String {
    super::drawn_words(world, TILE).unwrap_or_default()
}

/// Asserts that the tile says each of `expected`, one after the other.
pub(super) fn says_in_order(world: &World, expected: &[&str]) {
    let words = words(world);
    let mut rest = words.as_str();
    for part in expected {
        let Some((_, after)) = rest.split_once(part) else {
            panic!("the tile lacks {part:?} after what came before it in: {words}");
        };
        rest = after;
    }
}

fn press(world: &mut World, key: &str) {
    world.gesture(|app| app.press(key));
    world.settle();
}

fn button(world: &World, row: &str, name: &str) -> Option<String> {
    (world.screen().find(Target::key(row)).is_some())
        .then(|| world.screen().descendants(Target::key(row)))?
        .into_iter()
        .find(|n| n.role == "button" && n.name.as_deref() == Some(name))
        .and_then(|n| n.key)
}

fn click(world: &mut World, row: &str, name: &str) {
    let key = button(world, row, name)
        .unwrap_or_else(|| panic!("no {name} on {row}:\n{}", world.screen()));
    world.gesture(|app| app.click(Target::key(key)));
    world.settle();
}

fn sent(world: &World, cmd: &str, field: &str) -> Vec<Value> {
    (world.daemon.sent_of(cmd).iter())
        .map(|m| m[field].clone())
        .collect()
}

#[test]
fn homes_sessions_screen_lists_asks_turns_settled_agents_waits_and_snoozes_as_they_change() {
    let web = Session {
        activity: Some("Fixing the cache".into()),
        ..turn("web", 120)
    };
    let mut world = opened(
        vec![
            turn("api", 5),
            web.clone(),
            session("busy", "scheduled"),
            session("done", "idle"),
            Session {
                state: attn_protocol::SessionState::Idle,
                parent_session_id: Some(attn_protocol::SessionID::new("done")),
                ..turn("child", 30)
            },
            Session {
                state: attn_protocol::SessionState::Idle,
                crew_member: Some("trellis".into()),
                ..turn("crew", 30)
            },
            snoozed("nap", 90),
        ],
        vec![
            waiting("s-later", "Ship the release", "Land after review", 240),
            troubled("s-soon", "Rotate"),
        ],
    );
    let ask = |id: &str, from: &str, subject: &str| super::asks::ask(id, from, subject, 5, vec![]);
    super::asks::update_asks(
        &mut world,
        vec![
            ask("a-1", "busy", "Which bed?"),
            ask("a-2", "api", "Drop **the** `cache`?"),
            ask("a-3", "nap", "Not now"),
        ],
    );
    world.settle();
    says_in_order(
        &world,
        &[
            "New session",
            "ASKS",
            "api: Drop the cache?",
            "busy: Which bed?",
            "YOUR TURN",
            "2",
            "web",
            "2h ago",
            "Fixing the cache",
            "api",
            "5m ago",
            "SCHEDULED",
            "busy",
            "IDLE",
            "3",
            "child",
            "crew",
            "done",
            "WAITING",
            "Trellis: Rotate the keys",
            "in 3h",
            "s-soon Rotate · until s-rollout closes · resume blocked: the conversation is gone",
            "Trellis: Land after review",
            "in 4h",
            "s-later Ship the release · starts a session for it",
            "SNOOZED",
            "1",
            "nap",
            "in 2h",
        ],
    );
    let shown = words(&world);
    assert!(!shown.contains("Not now"), "a snoozed agent's ask: {shown}");
    assert!(
        !shown.contains("Take me to the next"),
        "Follow shows while a turn is open: {shown}"
    );

    super::asks::update_asks(&mut world, vec![]);
    world.daemon.emit(garden(vec![]));
    for owed in [turn("api", 5), web] {
        changes(
            &mut world,
            Session {
                turn_owed: None,
                turn_opened_at: None,
                state: attn_protocol::SessionState::Scheduled,
                ..owed
            },
        );
    }
    world.settle();
    says_in_order(
        &world,
        &[
            "New session",
            "Take me to the next",
            "3 scheduled",
            "SCHEDULED",
        ],
    );
    let shown = words(&world);
    for gone in ["ASKS", "YOUR TURN", "WAITING"] {
        assert!(!shown.contains(gone), "{gone} is empty in: {shown}");
    }

    // With queue mode off (desktop flow), owed turns group by state with no YOUR TURN or Follow.
    changes(&mut world, turn("api", 5));
    world.daemon.emit(attn_protocol::SettingsUpdatedMessage {
        settings: Some(std::collections::BTreeMap::from([(
            "queue_mode_enabled".into(),
            "false".into(),
        )])),
        ..attn_protocol::SettingsUpdatedMessage::new()
    });
    world.settle();
    let desktop_flow = words(&world);
    assert!(
        !desktop_flow.contains("YOUR TURN") && !desktop_flow.contains("Take me to the next"),
        "desktop flow omits YOUR TURN and Follow: {desktop_flow}"
    );
    assert!(
        desktop_flow.contains("WAITING FOR INPUT") && desktop_flow.contains("api"),
        "owed agent groups under its state in desktop flow: {desktop_flow}"
    );
}

#[test]
fn homes_sessions_screen_answers_every_key_and_press_of_the_sessions_view() {
    let mut blocked = troubled("s-blocked", "Rotate");
    blocked.continuation = Some(SeedContinuation {
        agent: "claude".into(),
        cwd: "/work/attn".into(),
        handover_placement: "reuse_cwd".into(),
        ..SeedContinuation::default()
    });
    let held = blocked.clone();
    let mut world = opened(
        vec![session("busy", "working"), snoozed("nap", 90)],
        vec![
            blocked,
            waiting("s-later", "Ship the release", "Land after review", 240),
        ],
    );
    world.daemon.on(
        "seed_resume",
        |r| json!({"event": "seed_resume_result", "request_id": r["request_id"], "success": true}),
    );
    world.daemon.on("seed_document_get", move |r| {
        super::garden::document_reply(r, Some(held.clone()))
    });

    press(&mut world, "n");
    assert!(
        world
            .screen()
            .find(Target::key("new-session.yolo"))
            .is_some(),
        "n did not open the launcher:\n{}",
        world.screen()
    );
    press(&mut world, "escape");

    let following = |world: &World| {
        (world.screen().descendants(Target::key(TILE)).into_iter())
            .find(|n| n.name.as_deref().is_some_and(|n| n.starts_with("Take me")))
            .map(|n| n.states)
            .unwrap_or_default()
    };
    let off = following(&world);
    press(&mut world, "o");
    assert_ne!(following(&world), off, "o turns Follow on");
    press(&mut world, "o");
    assert_eq!(following(&world), off, "o turns Follow off");

    press(&mut world, "u");
    assert!(sent(&world, "seed_resume", "seed_id").is_empty());
    press(&mut world, "j");
    press(&mut world, "w");
    assert!(
        sent(&world, "seed_wait_end", "seed_id").is_empty(),
        "a blocked wait takes no Wake now"
    );
    press(&mut world, "u");
    assert_eq!(sent(&world, "seed_resume", "seed_id"), ["s-blocked"]);

    press(&mut world, "down");
    press(&mut world, "w");
    assert_eq!(sent(&world, "seed_wait_end", "seed_id"), ["s-later"]);
    assert_eq!(sent(&world, "seed_wait_end", "action"), ["wake_now"]);
    press(&mut world, "c");
    assert!(
        (world.screen())
            .find(
                Target::role("dialog")
                    .name("Cancel the wait on s-later? Nothing wakes Trellis then.")
            )
            .is_some(),
        "Cancel asks nothing first:\n{}",
        world.screen()
    );
    assert_eq!(sent(&world, "seed_wait_end", "action"), ["wake_now"]);
    world.gesture(|app| app.click(Target::key("garden.wait.cancel.yes")));
    world.settle();
    assert_eq!(
        sent(&world, "seed_wait_end", "action"),
        ["wake_now", "cancel"]
    );

    press(&mut world, "j");
    press(&mut world, "left");
    assert!(button(&world, TILE, "Unsnooze").is_none(), "Left folds");
    press(&mut world, "right");
    press(&mut world, "enter");
    assert!(button(&world, TILE, "Unsnooze").is_none(), "Enter folds");
    press(&mut world, "enter");
    press(&mut world, "j");
    press(&mut world, "z");
    assert_eq!(sent(&world, "wake_turn", "session_id"), ["nap"]);
    click(&mut world, "agent.nap", "Unsnooze");
    assert_eq!(sent(&world, "wake_turn", "session_id"), ["nap", "nap"]);

    super::asks::update_asks(
        &mut world,
        vec![super::asks::ask("a-1", "busy", "Which bed?", 5, vec![])],
    );
    world.settle();
    for _ in 0..5 {
        press(&mut world, "up");
    }
    press(&mut world, "enter");
    assert!(
        world.screen().find(Target::key("asks.subject")).is_some(),
        "Enter on an ask did not open it:\n{}",
        world.screen()
    );
    press(&mut world, "escape");
    press(&mut world, "j");
    press(&mut world, "j");
    assert!(sent(&world, "seed_document_get", "seed_id").is_empty());
    press(&mut world, "enter");
    assert_eq!(sent(&world, "seed_document_get", "seed_id"), ["s-blocked"]);
    press(&mut world, "escape");

    click(&mut world, "wait.s-blocked", "Hand over");
    assert!(
        (world.screen())
            .find(Target::key("garden.handover.form"))
            .is_some(),
        "Hand over did not open the seed's handover:\n{}",
        world.screen()
    );
}

#[test]
fn follow_on_homes_sessions_screen_takes_the_window_to_the_agent_whose_turn_opens() {
    let mut world = opened(vec![session("busy", "working")], vec![]);
    press(&mut world, "o");
    assert!(sent(&world, "desktop_show_session", "session_id").is_empty());
    changes(&mut world, turn("busy", 0));
    assert_eq!(sent(&world, "desktop_show_session", "session_id"), ["busy"]);
}

#[test]
fn homes_sessions_screen_keeps_its_keys_when_the_person_goes_to_its_tile_again() {
    let mut world = opened(vec![session("busy", "working")], vec![]);
    world
        .daemon
        .on("get_command_usage", |r| super::palette::history(r, vec![]));
    super::palette::run_command(&mut world, "Open Sessions");
    world.settle();
    assert!(world.screen().find(Target::key("palette")).is_none());
    world.gesture(|app| app.key(chord(Action::DesktopSelect1)));
    world.settle();
    press(&mut world, "n");
    assert!(
        world
            .screen()
            .find(Target::key("new-session.yolo"))
            .is_some(),
        "n did not open the launcher:\n{}",
        world.screen()
    );
}

#[test]
fn an_ask_opened_from_homes_sessions_screen_hands_the_keys_to_the_agent_it_opens() {
    let mut world = opened(vec![session("busy", "working")], vec![]);
    super::asks::update_asks(
        &mut world,
        vec![super::asks::ask("a-1", "busy", "Which bed?", 5, vec![])],
    );
    world.settle();
    press(&mut world, "enter");
    world.gesture(|app| app.click(Target::key("asks.open-agent")));
    world.settle();
    press(&mut world, "n");
    assert!(
        world
            .screen()
            .find(Target::key("new-session.yolo"))
            .is_none(),
        "the screen took a key meant for the agent:\n{}",
        world.screen()
    );
}

#[test]
fn a_bots_turn_its_routine_chat_and_its_worker_show_on_homes_sessions_screen_only_while_bots_are_off()
 {
    let bot = Session {
        bot: Some("bot-1".into()),
        ..turn("helper", 5)
    };
    let routine = Session {
        routine: Some(7),
        ..session("rent check", "idle")
    };
    let worker = Session {
        worker_of: Some("bot-1".into()),
        ..session("orders table", "working")
    };
    let mut world = opened(vec![bot, routine, worker], vec![]);
    for name in ["helper", "rent check", "orders table"] {
        says_in_order(&world, &["YOUR TURN", name]);
    }
    let mut settings = BTreeMap::new();
    for key in ["queue_mode_enabled", "bots_enabled", "chat_agents_enabled"] {
        settings.insert(key.to_owned(), "true".to_owned());
    }
    world.daemon.emit(attn_protocol::SettingsUpdatedMessage {
        settings: Some(settings),
        ..attn_protocol::SettingsUpdatedMessage::new()
    });
    world.settle();
    let shown = words(&world);
    assert!(!shown.contains("YOUR TURN"), "a bot takes a turn: {shown}");
    assert!(
        !shown.contains("rent check"),
        "the routine chat is listed: {shown}"
    );
    assert!(
        !shown.contains("orders table"),
        "the worker is listed: {shown}"
    );
}

#[test]
fn homes_sessions_screen_keeps_its_cursor_and_keys_when_a_seed_it_opened_is_closed() {
    let mut world = opened(
        vec![],
        vec![
            waiting("s-first", "Ship the release", "Land it", 120),
            waiting("s-second", "Rotate the keys", "Rotate them", 180),
        ],
    );
    press(&mut world, "enter");
    assert_eq!(sent(&world, "seed_document_get", "seed_id"), ["s-first"]);
    press(&mut world, "escape");
    assert!(world.screen().find(Target::key("garden.close")).is_none());
    press(&mut world, "j");
    press(&mut world, "enter");
    assert_eq!(
        sent(&world, "seed_document_get", "seed_id"),
        ["s-first", "s-second"]
    );
}

#[test]
fn homes_sessions_screen_hears_keys_after_the_person_closes_a_panel() {
    for (open, close) in [
        ("titlebar.garden", "titlebar.garden"),
        ("titlebar.garden", "garden.close"),
        ("titlebar.automations", "escape"),
        ("titlebar.automations", "titlebar.automations"),
        ("titlebar.automations", "automations.close"),
        ("Manage crew", "escape"),
        ("Manage crew", "crew.close-page"),
    ] {
        let mut world = opened(vec![session("busy", "working")], vec![]);
        world
            .daemon
            .on("get_command_usage", |r| super::palette::history(r, vec![]));
        if open.starts_with("titlebar.") {
            world.gesture(|app| app.click(Target::key(open)));
        } else {
            super::palette::run_command(&mut world, open);
        }
        world.settle();
        if close == "escape" {
            press(&mut world, "escape");
        } else {
            world.gesture(|app| app.click(Target::key(close)));
            world.settle();
        }
        press(&mut world, "n");
        assert!(
            (world.screen())
                .find(Target::key("new-session.yolo"))
                .is_some(),
            "{open} closed with {close} left the screen deaf to n:\n{}",
            world.screen()
        );
    }
}

#[test]
fn a_seed_opened_as_a_tile_from_homes_sessions_screen_takes_the_keys() {
    let mut world = opened(
        vec![session("busy", "working")],
        vec![waiting("s-first", "Ship the release", "Land it", 120)],
    );
    let mut state = one_desktop(vec![session("busy", "working")]);
    let profile = state.profiles.as_mut().expect("profiles").remove(0);
    let mut desktop = state.desktops.as_mut().expect("desktops").remove(0);
    let tile = |id: &str, kind: &str, params: String| json!({"type": "tile", "tile_id": id, "tile_kind": kind, "tile_params": params});
    desktop.tree_json = row([
        pane("p0"),
        tile(
            "tile-sessions",
            "module",
            json!({ "module": "sessions", "screen": "home" }).to_string(),
        ),
        tile("tile-seed", "seed", "s-first".into()),
    ])
    .to_string();
    desktop.active_pane_id = "tile-seed".into();
    desktop.revision += 1;
    world.daemon.on("open_seed", move |r| {
        vec![
            attn_testkit::message(OpenSeedResultMessage {
                request_id: r["request_id"].as_str().map(str::to_owned),
                success: true,
                seed_id: "s-first".into(),
                desktop_id: Some(desktop.id.clone()),
                tile_id: Some("tile-seed".into()),
                ..OpenSeedResultMessage::new()
            }),
            attn_testkit::message(ProfileArrangementChangedMessage {
                profile: profile.clone(),
                desktops: vec![desktop.clone()],
                ..ProfileArrangementChangedMessage::new()
            }),
        ]
    });
    press(&mut world, "down");
    press(&mut world, "enter");
    world.gesture(|app| app.click(Target::key("garden.open-tile")));
    world.settle();
    assert!(world.screen().find(Target::key("tile.tile-seed")).is_some());
    press(&mut world, "n");
    assert!(
        (world.screen())
            .find(Target::key("new-session.yolo"))
            .is_none(),
        "the screen took a key meant for the seed's tile:\n{}",
        world.screen()
    );
}

#[test]
fn homes_sessions_screen_lists_an_idle_bot_as_waiting_while_a_question_that_it_brought_is_open() {
    let mut state = with_bots(
        queue(one_desktop(vec![
            bot_session("s-ledger", "ledger", "Ledger", "idle"),
            bot_session("s-scout", "scout", "Scout", "idle"),
            session("web", "idle"),
        ])),
        true,
    );
    state.bots = Some(vec![
        bot("ledger", "Ledger", "s-ledger"),
        bot("scout", "Scout", "s-scout"),
    ]);
    let mut world = opened_with(state, vec![]);
    says_in_order(&world, &["IDLE", "Ledger", "Scout", "web"]);

    let which = super::asks::cache_store().parts;
    let asked = super::asks::ask("a-1", "s-ledger", "Which one?", 1, which);
    super::asks::update_asks(&mut world, vec![asked]);
    says_in_order(
        &world,
        &["WAITING FOR INPUT", "Ledger", "IDLE", "Scout", "web"],
    );
    let dot = |world: &World, row: &str| {
        let row = Target::key(row.to_owned());
        let parts = world.screen().descendants(row);
        let dot = parts.into_iter().find(|part| part.role == "image");
        dot.and_then(|dot| dot.name).unwrap_or_default()
    };
    assert_eq!(dot(&world, "agent.s-ledger"), "waiting_input");
    assert_eq!(dot(&world, "agent.s-scout"), "idle");

    super::asks::update_asks(&mut world, vec![]);
    says_in_order(&world, &["IDLE", "Ledger", "Scout", "web"]);
}

#[test]
fn a_bot_whose_run_failed_shows_as_failed_beside_an_open_question_whichever_came_first() {
    let ledger = |failure: Option<&str>| Session {
        failure: failure.map(attn_protocol::ChatFailureKind::from_wire),
        ..bot_session("s-ledger", "ledger", "Ledger", "idle")
    };
    let mut state = with_bots(
        queue(one_desktop(vec![ledger(None), session("web", "idle")])),
        true,
    );
    state.bots = Some(vec![bot("ledger", "Ledger", "s-ledger")]);
    let mut world = opened_with(state, vec![]);
    let asks = |world: &mut World, open: bool| {
        let which = super::asks::cache_store().parts;
        let asked = super::asks::ask("a-1", "s-ledger", "Which one?", 1, which);
        super::asks::update_asks(world, Vec::from_iter(open.then_some(asked)));
    };
    let fails = |world: &mut World, failure: Option<&str>| {
        world.daemon.emit(SessionStateChangedMessage {
            session: ledger(failure),
            ..SessionStateChangedMessage::new()
        });
        world.settle();
    };
    let row = |world: &World| world.screen().get(Target::key("sidebar.bot.ledger")).value;

    asks(&mut world, true);
    says_in_order(&world, &["WAITING FOR INPUT", "Ledger", "IDLE", "web"]);
    assert_eq!(row(&world).as_deref(), Some("a question for you"));
    fails(&mut world, Some("no_credit"));
    says_in_order(&world, &["FAILED", "Ledger", "IDLE", "web"]);
    assert_eq!(row(&world).as_deref(), Some("failed, a question for you"));
    fails(&mut world, None);
    says_in_order(&world, &["WAITING FOR INPUT", "Ledger", "IDLE", "web"]);

    asks(&mut world, false);
    fails(&mut world, Some("no_credit"));
    says_in_order(&world, &["FAILED", "Ledger", "IDLE", "web"]);
    assert_eq!(row(&world).as_deref(), Some("failed"));
    asks(&mut world, true);
    says_in_order(&world, &["FAILED", "Ledger", "IDLE", "web"]);
    assert_eq!(row(&world).as_deref(), Some("failed, a question for you"));
}
