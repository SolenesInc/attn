use attn_app::Action;
use attn_protocol::{
    AutomationProvenance, Profile, ProfileArrangementChangedMessage, ProfileID, Session,
    SessionUnregisteredMessage,
};
use attn_testkit::{Daemon, Target, World};

use super::super::palette::{self, run_command};
use super::super::queue::{
    ago, changes, daemon_shows, home_desktop, one_desktop, queue, sent_ids, tile_close_succeeded,
    turn, with_home_switching,
};
use super::super::sidebar::{chord, session};
use super::{click, has};

fn run(id: &str, run_id: &str, owed_minutes_ago: Option<i64>) -> Session {
    let base = match owed_minutes_ago {
        Some(minutes) => turn(id, minutes),
        None => session(id, "working"),
    };
    Session {
        automations_queue: Some(true),
        automation: Some(AutomationProvenance {
            definition_id: 1,
            definition_name: "Review".into(),
            run_id: run_id.into(),
            trigger_type: "manual".into(),
            ..AutomationProvenance::default()
        }),
        ..base
    }
}

fn joining(id: &str, owed_minutes_ago: Option<i64>) -> Session {
    Session {
        automations_queue: None,
        ..run(id, id, owed_minutes_ago)
    }
}

fn delegated(id: &str, from: &str, owed_minutes_ago: Option<i64>) -> Session {
    let base = match owed_minutes_ago {
        Some(minutes) => turn(id, minutes),
        None => session(id, "working"),
    };
    Session {
        automations_queue: Some(true),
        dispatcher_session_id: Some(attn_protocol::SessionID::new(from)),
        ..base
    }
}

fn at_home(world: &World) -> bool {
    world
        .screen()
        .get(Target::key("sidebar.home"))
        .value
        .as_deref()
        == Some("current")
}

fn superseded(mut session: Session) -> Session {
    if let Some(automation) = &mut session.automation {
        automation.superseded = Some(true);
    }
    session
}

fn value(world: &World, key: &str) -> String {
    world
        .screen()
        .get(Target::key(key))
        .value
        .unwrap_or_default()
}

fn next_run(world: &mut World) {
    world.gesture(|app| app.key(chord(Action::SessionNextRun)));
}

#[test]
fn in_queue_flow_runs_show_flat_under_automations_and_finished_runs_fold() {
    let finished = Session {
        state: attn_protocol::SessionState::Idle,
        state_since: ago(15),
        ..run("run-done", "r3", None)
    };
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        session("manual", "working"),
        run("run-a", "r1", Some(60)),
        run("run-b", "r2", Some(30)),
        finished,
    ]))));
    assert!(has(&world, "queue-run.run-a"));
    assert!(has(&world, "queue-run.run-b"));
    assert!(!has(&world, "queue-turn.run-a"));
    assert!(!has(&world, "queue-run.run-done"));
    assert!(has(&world, "sidebar.automations.finished"));

    next_run(&mut world);
    assert_eq!(sent_ids(&world, "desktop_show_session"), ["run-a"]);

    click(&mut world, "queue-run.run-b.settle");
    assert_eq!(sent_ids(&world, "settle_turn"), ["run-b"]);

    click(&mut world, "queue.runs.needing");
    assert_eq!(sent_ids(&world, "desktop_show_session"), ["run-a", "run-a"]);

    click(&mut world, "sidebar.automations.finished");
    assert!(has(&world, "queue-run.run-done"));
}

#[test]
fn only_the_current_singleton_counts_and_a_superseded_question_stays_reachable() {
    let previous = superseded(Session {
        state: attn_protocol::SessionState::Recoverable,
        ..run("previous", "old", None)
    });
    let older = superseded(Session {
        state: attn_protocol::SessionState::Recoverable,
        ..run("older", "older", None)
    });
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        previous.clone(),
        older,
        run("current", "current", None),
    ]))));
    assert!(has(&world, "queue-run.current"));
    assert!(!has(&world, "queue-run.previous"));
    assert!(!has(&world, "queue-run.older"));

    changes(
        &mut world,
        Session {
            turn_owed: Some(true),
            turn_opened_at: Some(ago(5)),
            ..previous
        },
    );
    assert!(has(&world, "queue.runs.needing"));
    next_run(&mut world);
    assert_eq!(sent_ids(&world, "desktop_show_session"), ["previous"]);

    changes(&mut world, superseded(run("current", "current", None)));
    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
    assert_eq!(value(&world, "queue-bar.runs"), "0 runs, 1 need you");
    click(&mut world, "queue-bar.runs");
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        ["previous", "previous"]
    );
}

fn run_of(id: &str, definition_id: i64, name: &str, owed: bool) -> Session {
    let mut session = run(id, id, owed.then_some(30));
    if let Some(automation) = &mut session.automation {
        automation.definition_id = definition_id;
        automation.definition_name = name.into();
    }
    session
}

fn hover(world: &mut World, key: &str) {
    let [x, y, w, h] = world.screen().bounds(Target::key(key)).expect("it shows");
    world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
}

const PEEK: &str = "queue-bar.runs-peek";

fn text_of(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key)).and_then(|n| n.name)
}

#[test]
fn the_waiting_pill_key_palette_and_bar_follow_the_flat_order_across_automations() {
    let alpha = run_of("alpha", 1, "Alpha", true);
    let beta = Session {
        turn_opened_at: Some(ago(45)),
        ..run_of("beta", 2, "Beta", true)
    };
    let zulu = Session {
        turn_opened_at: Some(ago(60)),
        ..run_of("zulu", 3, "Zulu", true)
    };
    let sessions = [&alpha, &beta, &zulu];
    let mut world = World::start(crate::wire::queue::with_home_switching(
        palette::daemon(
            queue(one_desktop(vec![alpha.clone(), beta.clone(), zulu.clone()])),
            vec![],
        ),
        queue(one_desktop(vec![alpha.clone(), beta.clone(), zulu.clone()])),
    ));

    let [zulu_y, beta_y, alpha_y] =
        ["zulu", "beta", "alpha"].map(|id| world.rect(&format!("queue-run.{id}"))[1]);
    assert!(zulu_y < beta_y && beta_y < alpha_y);

    click(&mut world, "queue.runs.needing");
    assert_eq!(sent_ids(&world, "desktop_show_session"), ["zulu"]);
    daemon_shows(&mut world, &sessions, "zulu");

    next_run(&mut world);
    run_command(&mut world, "Jump to the oldest automation turn");
    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
    hover(&mut world, "queue-bar.runs");
    assert!(has(&world, &format!("{PEEK}.agent:zulu.tag")));
    assert!(!has(&world, &format!("{PEEK}.agent:beta.tag")));
    click(&mut world, "queue-bar.runs");
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        ["zulu", "zulu", "zulu", "zulu"]
    );

    daemon_shows(&mut world, &sessions, "zulu");
    world.gesture(|app| {
        app.move_to((600.0, 500.0));
        app.key(chord(Action::SessionGoToDashboard));
    });
    world.advance(std::time::Duration::from_secs(1));
    if let Some(wake_at) = world.runtime().wake_deadline() {
        let wake_at = std::time::Duration::from_secs_f64(wake_at);
        world.advance(wake_at.saturating_sub(world.now()));
    }
    assert!(
        world.runtime_is_at_rest(),
        "next wake: {:?}",
        world.runtime().wake_deadline()
    );
}

#[test]
fn the_jump_key_never_opens_the_automations_queue_and_the_next_run_key_opens_its_oldest_turn_in_both_flows()
 {
    for queue_flow in [true, false] {
        let sessions = vec![
            run("run", "r1", Some(90)),
            delegated("delegate", "run", Some(120)),
            joining("joining", Some(60)),
            turn("agent", 30),
        ];
        let start = one_desktop(sessions.clone());
        let mut world =
            World::start(Daemon::scripted().state(if queue_flow { queue(start) } else { start }));
        let flow = if queue_flow {
            "queue flow"
        } else {
            "desktop flow"
        };

        world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
        assert_eq!(
            sent_ids(&world, "desktop_show_session"),
            ["joining"],
            "{flow}: the jump key opens the queue's oldest turn, a run that joins the queue"
        );
        let all: Vec<&Session> = sessions.iter().collect();
        daemon_shows(&mut world, &all, "joining");
        next_run(&mut world);
        assert_eq!(
            sent_ids(&world, "desktop_show_session"),
            ["joining", "delegate"],
            "{flow}: the next-run key opens the automations queue's oldest turn, a delegate of a run"
        );

        changes(&mut world, delegated("delegate", "run", None));
        changes(&mut world, run("run", "r1", None));
        daemon_shows(&mut world, &all, "agent");
        next_run(&mut world);
        world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
        assert_eq!(
            sent_ids(&world, "desktop_show_session"),
            ["joining", "delegate", "joining"],
            "{flow}: with none owed the next-run key does nothing, and the jump key still skips the automations queue"
        );
    }
}

#[test]
fn settling_the_automations_queue_walks_it_then_the_queue_then_home() {
    let sessions = vec![
        turn("agent", 50),
        run("first", "r1", Some(40)),
        delegated("second", "first", Some(30)),
    ];
    let all: Vec<&Session> = sessions.iter().collect();
    let mut world = World::start(with_home_switching(
        Daemon::scripted(),
        queue(one_desktop(sessions.clone())),
    ));
    let settle = |world: &mut World| world.gesture(|app| app.key(chord(Action::SessionSettle)));

    next_run(&mut world);
    daemon_shows(&mut world, &all, "first");
    settle(&mut world);
    changes(&mut world, run("first", "r1", None));
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        ["first", "second"],
        "a settled turn of the automations queue opens its next owed turn"
    );

    daemon_shows(&mut world, &all, "second");
    settle(&mut world);
    changes(&mut world, delegated("second", "first", None));
    assert_eq!(sent_ids(&world, "settle_turn"), ["first", "second"]);
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        ["first", "second", "agent"],
        "past the automations queue's last turn the queue's oldest turn opens"
    );

    daemon_shows(&mut world, &all, "agent");
    changes(&mut world, run("first", "r1", Some(0)));
    settle(&mut world);
    changes(&mut world, session("agent", "working"));
    assert!(
        at_home(&world),
        "a settled queue turn goes home though a run is owed"
    );
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        ["first", "second", "agent"]
    );

    next_run(&mut world);
    daemon_shows(&mut world, &all, "first");
    settle(&mut world);
    changes(&mut world, run("first", "r1", None));
    assert!(at_home(&world), "home once neither queue owes a turn");

    changes(&mut world, run("first", "r1", Some(0)));
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        ["first", "second", "agent", "first"],
        "home follows the queue, not the automations queue"
    );
    changes(&mut world, turn("agent", 0));
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        ["first", "second", "agent", "first", "agent"]
    );
}

#[test]
fn closing_an_automations_queue_agent_walks_that_queue_then_the_queue_then_home() {
    let (agent, first, second) = (
        turn("agent", 50),
        run("first", "r1", Some(40)),
        delegated("second", "first", Some(30)),
    );
    let (idle, last) = (session("idle", "working"), run("last", "r3", Some(10)));
    let mut world = World::start(with_home_switching(
        Daemon::scripted(),
        queue(one_desktop(vec![
            agent.clone(),
            first.clone(),
            second.clone(),
            idle.clone(),
        ])),
    ));
    let close = |world: &mut World, leaving: &Session, left: &[&Session]| {
        daemon_shows(world, &[&[leaving][..], left].concat(), leaving.id.as_str());
        world.gesture(|app| app.key(chord(Action::SessionClose)));
        world.daemon.emit(SessionUnregisteredMessage {
            session: leaving.clone(),
            ..SessionUnregisteredMessage::new()
        });
        daemon_shows(world, left, left[0].id.as_str());
        tile_close_succeeded(world, Some(leaving.id.as_str()));
    };

    next_run(&mut world);
    close(&mut world, &first, &[&agent, &second, &idle]);
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        ["first", "second"],
        "closing a turn of the automations queue opens its next owed turn"
    );

    close(&mut world, &second, &[&agent, &idle]);
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        ["first", "second", "agent"],
        "past the automations queue's last turn the queue's oldest turn opens"
    );

    changes(&mut world, last.clone());
    close(&mut world, &agent, &[&last, &idle]);
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        ["first", "second", "agent"],
        "closing a queue agent never opens the automations queue"
    );

    next_run(&mut world);
    close(&mut world, &last, &[&idle]);
    assert_eq!(sent_ids(&world, "desktop_close_tile").len(), 4);
    assert!(at_home(&world), "home once neither queue owes a turn");
    changes(&mut world, turn("idle", 0));
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        ["first", "second", "agent", "last", "idle"],
        "home follows the queue"
    );
}

#[test]
fn closing_one_of_two_tiles_of_a_waiting_run_stays_on_its_desktop() {
    use super::super::sidebar::{desktop, pane, state};

    let shared = Session {
        agent: "codex".into(),
        ..run("shared", "r1", Some(30))
    };
    let mut first = pane("d1", "first", "shared");
    first.runtime_id = attn_protocol::TerminalID::new("term-one");
    let mut second = pane("d1", "second", "shared");
    second.runtime_id = attn_protocol::TerminalID::new("term-two");
    let review = desktop("d1", "a", "Review", vec![first, second.clone()]);
    let mut world = World::start(with_home_switching(
        Daemon::scripted(),
        queue(state(vec![shared.clone()], vec![review])),
    ));
    next_run(&mut world);
    world.gesture(|app| app.key(chord(Action::SessionClose)));
    let closes = world.daemon.sent_of("desktop_close_tile");
    assert_eq!(closes.len(), 1);
    assert_eq!(closes[0]["tile_id"], "first");
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "d1".into(),
            ..Profile::default()
        },
        desktops: vec![home_desktop(), desktop("d1", "a", "Review", vec![second])],
        ..ProfileArrangementChangedMessage::new()
    });
    tile_close_succeeded(&mut world, None);

    assert!(!at_home(&world));
    assert!(has(&world, "tile.second.header"));
    assert!(has(&world, "queue-run.shared.settle"));
    world.gesture(|app| app.type_text("x"));
    let input = world.daemon.sent_of("pty_input");
    assert_eq!(input.len(), 1);
    assert_eq!(input[0]["id"], "term-two");
    assert_eq!(input[0]["data"], "x");
    world.gesture(|app| app.key(chord(Action::SessionClose)));
    let closes = world.daemon.sent_of("desktop_close_tile");
    assert_eq!(closes.len(), 2);
    assert_eq!(closes[1]["tile_id"], "second");
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: "d1".into(),
            ..Profile::default()
        },
        desktops: vec![home_desktop(), desktop("d1", "a", "Review", vec![])],
        ..ProfileArrangementChangedMessage::new()
    });
    tile_close_succeeded(&mut world, Some("shared"));
    assert!(
        at_home(&world),
        "the successful last tile close is enough to advance"
    );
    world.daemon.emit(SessionUnregisteredMessage {
        session: shared,
        ..SessionUnregisteredMessage::new()
    });
    world.settle();
    world.automate("at_rest", serde_json::json!({})).unwrap();
}

#[test]
fn the_rail_marks_each_waiting_agent_of_the_automations_queue_once_where_it_sits_and_only_the_next_run_key_opens_it()
 {
    use super::super::sidebar::{desktop, pane, state};
    let mut work = desktop("work", "a", "Work", vec![pane("work", "p-agent", "agent")]);
    work.shortcut_slot = Some(1);
    let mut numbered = desktop(
        "numbered",
        "b",
        "Reports",
        vec![pane("numbered", "p-run", "run")],
    );
    numbered.shortcut_slot = Some(2);
    let mixed = desktop(
        "mixed",
        "c",
        "Mixed",
        vec![
            pane("mixed", "p-manual", "manual"),
            pane("mixed", "p-delegate", "delegate"),
        ],
    );
    let alone = desktop(
        "alone",
        "d",
        "Review",
        vec![pane("alone", "p-alone", "alone")],
    );
    let mut world = World::start(Daemon::scripted().state(state(
        vec![
            turn("agent", 10),
            run("run", "r1", Some(90)),
            session("manual", "working"),
            delegated("delegate", "run", Some(60)),
            run("alone", "r2", Some(30)),
        ],
        vec![work, numbered, mixed, alone],
    )));
    world.gesture(|app| app.key(chord(Action::SessionToggleSidebar)));
    let waiting_chips = |world: &World| -> Vec<String> {
        world
            .screen()
            .children(Target::key("rail.desktops"))
            .into_iter()
            .filter_map(|chip| chip.name)
            .filter(|name| name.ends_with(", has turns waiting"))
            .map(|name| name.split([' ', ',']).next().unwrap_or_default().to_owned())
            .collect()
    };
    assert_eq!(
        waiting_chips(&world),
        ["Work", "Reports", "Mixed"],
        "a waiting agent of the automations queue marks the numbered or mixed desktop that holds it"
    );
    assert_eq!(
        text_of(&world, "rail.automations").as_deref(),
        Some("Automations · 1 run, 1 needs you"),
        "the Automations chip counts only the automation-only desktop's run"
    );

    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    assert_eq!(sent_ids(&world, "desktop_show_session"), ["agent"]);
    next_run(&mut world);
    changes(&mut world, run("run", "r1", None));
    next_run(&mut world);
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        ["agent", "run", "delegate"],
        "the next-run key opens the numbered desktop's run, then the mixed desktop's delegate"
    );
    assert_eq!(waiting_chips(&world), ["Work", "Mixed"]);

    changes(&mut world, delegated("delegate", "run", None));
    world.gesture(|app| app.key(chord(Action::SessionJumpToWaiting)));
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        ["agent", "run", "delegate", "agent"],
        "the jump key never opens an agent of the automations queue"
    );
    assert_eq!(waiting_chips(&world), ["Work"]);
    world.advance(std::time::Duration::from_secs(1));
    assert!(world.runtime_is_at_rest(), "the rail's entrance settles");
}
