use attn_app::Action;
use attn_protocol::{
    AutomationProvenance, Profile, ProfileArrangementChangedMessage, Session,
    SessionUnregisteredMessage,
};
use attn_testkit::{Daemon, Target, World};

use super::super::palette::{self, run_command};
use super::super::queue::{
    ago, changes, daemon_shows, one_desktop, queue, sent_ids, tile_close_succeeded, turn,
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
        dispatcher_session_id: Some(from.into()),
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
        state: "idle".into(),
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
fn the_runs_that_need_you_show_as_a_waiting_pill_on_the_automations_heading_beside_all() {
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        run("run-a", "r1", Some(60)),
        run("run-b", "r2", Some(30)),
    ]))));
    let [hx, hy, hw, hh] = world.rect("queue.runs");
    let [x, y, w, h] = world.rect("queue.runs.needing");
    assert!(x >= hx && x + w <= hx + hw, "the pill stays in the heading");
    assert!(
        y >= hy && y + h <= hy + hh,
        "the pill shares the heading's line"
    );

    let heading = world.screen().get(Target::key("queue.runs"));
    assert_eq!(
        (
            heading.role.as_str(),
            heading.name.as_deref(),
            heading.description.as_deref()
        ),
        (
            "heading",
            Some("Automations"),
            Some("Runs of automations that stay out of the queue, and the agents they delegate to")
        )
    );
    click(&mut world, "queue.runs.all");
    assert!(has(&world, "automations.sheet"));
}

#[test]
fn only_the_current_singleton_counts_and_a_superseded_question_stays_reachable() {
    let previous = superseded(Session {
        state: "recoverable".into(),
        ..run("previous", "old", None)
    });
    let older = superseded(Session {
        state: "recoverable".into(),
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

#[test]
fn in_desktop_flow_the_settle_key_settles_the_run_on_screen_and_stays_there() {
    let sessions = vec![
        session("s1", "working"),
        run("r1", "a", Some(120)),
        run("r2", "b", Some(60)),
    ];
    let mut world = World::start(palette::daemon(one_desktop(sessions.clone()), vec![]));
    assert!(!has(&world, "queue.runs"));

    next_run(&mut world);
    let all: Vec<&Session> = sessions.iter().collect();
    daemon_shows(&mut world, &all, "r1");
    world.gesture(|app| app.key(chord(Action::SessionSettle)));
    assert_eq!(sent_ids(&world, "settle_turn"), ["r1"]);
    changes(&mut world, run("r1", "a", None));
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        ["r1"],
        "settling in desktop flow never moves the user"
    );
}

#[test]
fn the_settle_key_on_an_automations_queue_agent_owed_no_turn_moves_to_that_queue_then_the_queue_then_home()
 {
    let mut sessions = vec![
        run("r0", "z", None),
        run("r1", "a", Some(60)),
        turn("a", 30),
    ];
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(sessions.clone()))));
    world.gesture(|app| app.click(Target::key("queue.desktop.1")));
    let settle_on_r0 = |world: &mut World, sessions: &[Session]| {
        let all: Vec<&Session> = sessions.iter().collect();
        daemon_shows(world, &all, "r0");
        world.gesture(|app| app.key(chord(Action::SessionSettle)));
    };

    settle_on_r0(&mut world, &sessions);
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        ["r1"],
        "the head of the automations queue first"
    );

    sessions[1] = run("r1", "a", None);
    changes(&mut world, sessions[1].clone());
    settle_on_r0(&mut world, &sessions);
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        ["r1", "a"],
        "then the head of the queue"
    );

    sessions[2] = session("a", "working");
    changes(&mut world, sessions[2].clone());
    settle_on_r0(&mut world, &sessions);
    assert!(at_home(&world), "with no head in either queue, Home");
    assert!(world.daemon.sent_of("settle_turn").is_empty());
}

#[test]
fn the_waiting_peek_lists_a_run_that_joins_the_queue_and_leaves_out_the_automations_queue() {
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        turn("a", 50),
        joining("joins", Some(40)),
        run("r1", "r1", Some(30)),
        delegated("d1", "r1", Some(20)),
    ]))));
    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
    hover(&mut world, "queue-bar.pill");
    assert!(has(&world, "queue-bar.peek.agent:joins"));
    assert!(!has(&world, "queue-bar.peek.agent:r1"));
    assert!(!has(&world, "queue-bar.peek.agent:d1"));
}

fn run_of(id: &str, definition_id: i64, name: &str, owed: bool) -> Session {
    let mut session = run(id, id, owed.then_some(30));
    if let Some(automation) = &mut session.automation {
        automation.definition_id = definition_id;
        automation.definition_name = name.into();
    }
    session
}

fn collapsed(sessions: Vec<Session>) -> World {
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(sessions))));
    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
    world
}

fn hover(world: &mut World, key: &str) {
    let [x, y, w, h] = world.screen().bounds(Target::key(key)).expect("it shows");
    world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
}

const PEEK: &str = "queue-bar.runs-peek";

fn text_of(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key)).and_then(|n| n.name)
}

fn bar_runs() -> Vec<Session> {
    vec![
        run_of("n1", 1, "Nightly docs sweep", true),
        run_of("n2", 1, "Nightly docs sweep", false),
        run_of("p1", 2, "Reviewer", true),
        turn("a", 9),
    ]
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
    let mut world = World::start(palette::daemon(
        queue(one_desktop(vec![alpha.clone(), beta.clone(), zulu.clone()])),
        vec![],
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
fn the_runs_chip_is_absent_without_runs_and_counts_them_and_opens_the_oldest_when_pressed() {
    let world = collapsed(vec![turn("a", 9)]);
    assert!(!has(&world, "queue-bar.runs"));
    assert_eq!(
        text_of(&world, "queue-bar.pill").as_deref(),
        Some("1 waiting · a")
    );

    let mut world = collapsed(bar_runs());
    assert_eq!(value(&world, "queue-bar.runs"), "3 runs, 2 need you");
    hover(&mut world, "queue-bar.runs");
    assert!(has(&world, PEEK));
    click(&mut world, "queue-bar.runs");
    assert_eq!(sent_ids(&world, "desktop_show_session"), ["n1"]);
    assert!(!has(&world, PEEK), "walking closes the peek");
}

#[test]
fn the_runs_peek_lists_every_run_by_automation_and_tags_the_one_the_key_opens() {
    let mut sessions = bar_runs();
    sessions.extend([
        delegated("d1", "n1", Some(20)),
        delegated("d2", "closed-run", Some(10)),
    ]);
    let mut world = collapsed(sessions.clone());
    let all: Vec<&Session> = sessions.iter().collect();
    next_run(&mut world);
    daemon_shows(&mut world, &all, "n1");
    hover(&mut world, "queue-bar.runs");

    assert_eq!(
        text_of(&world, &format!("{PEEK}.group:1")).as_deref(),
        Some("Nightly docs sweep")
    );
    assert_eq!(
        text_of(&world, &format!("{PEEK}.group:1.detail")).as_deref(),
        Some("2 need you · 3 runs"),
        "a delegate counts with the run it descends from"
    );
    assert_eq!(
        text_of(&world, &format!("{PEEK}.group:2.detail")).as_deref(),
        Some("1 need you · 1 run")
    );
    assert_eq!(
        text_of(&world, &format!("{PEEK}.group:0")).as_deref(),
        Some("Delegated from a closed run")
    );
    assert_eq!(
        text_of(&world, &format!("{PEEK}.group:0.detail")).as_deref(),
        Some("1 need you · 1 run")
    );
    assert!(has(&world, &format!("{PEEK}.agent:n1.tag")));
    assert!(!has(&world, &format!("{PEEK}.agent:p1.tag")));
    assert!(
        !has(&world, &format!("{PEEK}.agent:a")),
        "turns stay out of it"
    );
    assert!(
        text_of(&world, &format!("{PEEK}.more"))
            .unwrap()
            .starts_with("These stay out of the queue")
    );

    click(&mut world, &format!("{PEEK}.agent:n2"));
    assert_eq!(sent_ids(&world, "desktop_show_session"), ["n1", "n2"]);
    assert!(!has(&world, PEEK));
}

#[test]
fn a_long_automation_name_in_the_runs_peek_ends_before_its_run_count_begins() {
    const LONG: &str = "Nightly verify that deployment artifacts match the signed manifests and publish the staging release report";
    for (width, scale) in [(1024.0, "1"), (1200.0, "1.5")] {
        let mut state = queue(one_desktop(vec![run_of("n1", 1, LONG, true)]));
        state
            .settings
            .get_or_insert_with(Default::default)
            .insert("uiScale".into(), scale.into());
        let mut world = World::start_sized(Daemon::scripted().state(state), (width, 600.0));
        world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
        hover(&mut world, "queue-bar.runs");

        let row = format!("{PEEK}.group:1");
        let elements = world.runtime().elements();
        let drawn = |key: String| {
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key.as_str()))
                .unwrap_or_else(|| panic!("{key} is drawn"))
        };
        let (name, count) = (
            drawn(format!("{row}.title")),
            drawn(format!("{row}.detail")),
        );
        assert_eq!(count.text.as_deref(), Some("1 need you · 1 run"));
        let case = format!("{width} wide at {scale}x text");
        assert!(
            name.visible[0] + name.visible[2] <= count.visible[0] + 0.5,
            "{case}: the name {:?} runs into its count {:?}",
            name.visible,
            count.visible
        );
        assert!(
            (count.rect[0] - count.visible[0]).abs() < 0.5
                && (count.rect[2] - count.visible[2]).abs() < 0.5,
            "{case}: the count {:?} is clipped to {:?}",
            count.rect,
            count.visible
        );
    }
}

#[test]
fn the_runs_peek_closes_with_its_last_run_and_the_chip_comes_back_closed() {
    let mut world = collapsed(bar_runs());
    hover(&mut world, "queue-bar.runs");
    assert!(has(&world, PEEK));

    for session in bar_runs().into_iter().take(3) {
        world
            .daemon
            .emit(attn_protocol::SessionUnregisteredMessage {
                session,
                ..attn_protocol::SessionUnregisteredMessage::new()
            });
    }
    world.settle();
    assert!(!has(&world, "queue-bar.runs"));
    assert!(!has(&world, PEEK));

    world.gesture(|app| app.move_to((600.0, 500.0)));
    for session in bar_runs() {
        changes(&mut world, session);
    }
    assert!(has(&world, "queue-bar.runs"));
    assert!(!has(&world, PEEK));
}

#[test]
fn an_offline_automation_run_owed_a_turn_stays_active_in_the_queue_sidebar() {
    let mut offline_owed = run_of("off-owed", 1, "Nightly", true);
    offline_owed.host = Some("outpost-offline".into());
    let mut state = queue(one_desktop(vec![offline_owed]));
    state.outposts = Some(vec![attn_protocol::OutpostInfo {
        id: "outpost-offline".into(),
        name: "box".into(),
        destination: "box".into(),
        state: "lost".into(),
        reach: "unreachable".into(),
        ..attn_protocol::OutpostInfo::default()
    }]);
    let world = World::start(Daemon::scripted().state(state));
    assert!(
        has(&world, "queue-run.off-owed"),
        "offline owed run must stay in active runs, not buried under finished:\n{}",
        world.screen()
    );
    assert!(world.runtime_is_at_rest());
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
fn settling_the_automations_queue_walks_it_then_returns_to_the_queue_s_oldest_turn() {
    let sessions = vec![
        turn("agent", 50),
        run("first", "r1", Some(40)),
        delegated("second", "first", Some(30)),
    ];
    let all: Vec<&Session> = sessions.iter().collect();
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(sessions.clone()))));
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
}

#[test]
fn settling_the_automations_queue_s_last_turn_with_nothing_owed_in_the_queue_goes_home_following_it()
 {
    let sessions = vec![session("agent", "working"), run("only", "r1", Some(40))];
    let all: Vec<&Session> = sessions.iter().collect();
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(sessions.clone()))));
    next_run(&mut world);
    daemon_shows(&mut world, &all, "only");
    world.gesture(|app| app.key(chord(Action::SessionSettle)));
    changes(&mut world, run("only", "r1", None));
    assert!(at_home(&world), "home once neither queue owes a turn");

    changes(&mut world, run("only", "r1", Some(0)));
    assert_eq!(
        sent_ids(&world, "desktop_show_session"),
        ["only"],
        "home follows the queue, not the automations queue"
    );
    changes(&mut world, turn("agent", 0));
    assert_eq!(sent_ids(&world, "desktop_show_session"), ["only", "agent"]);
}

#[test]
fn closing_an_automations_queue_agent_walks_that_queue_then_the_queue_then_home() {
    let (agent, first, second) = (
        turn("agent", 50),
        run("first", "r1", Some(40)),
        delegated("second", "first", Some(30)),
    );
    let (idle, last) = (session("idle", "working"), run("last", "r3", Some(10)));
    let mut world = World::start(Daemon::scripted().state(queue(one_desktop(vec![
        agent.clone(),
        first.clone(),
        second.clone(),
        idle.clone(),
    ]))));
    let close = |world: &mut World, leaving: &Session, left: &[&Session]| {
        daemon_shows(world, &[&[leaving][..], left].concat(), &leaving.id);
        world.gesture(|app| app.key(chord(Action::SessionClose)));
        world.daemon.emit(SessionUnregisteredMessage {
            session: leaving.clone(),
            ..SessionUnregisteredMessage::new()
        });
        daemon_shows(world, left, &left[0].id);
        tile_close_succeeded(world, Some(&leaving.id));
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
    first.runtime_id = "term-one".into();
    let mut second = pane("d1", "second", "shared");
    second.runtime_id = "term-two".into();
    let review = desktop("d1", "a", "Review", vec![first, second.clone()]);
    let mut world =
        World::start(Daemon::scripted().state(queue(state(vec![shared.clone()], vec![review]))));
    next_run(&mut world);
    world.gesture(|app| app.key(chord(Action::SessionClose)));
    let closes = world.daemon.sent_of("desktop_close_tile");
    assert_eq!(closes.len(), 1);
    assert_eq!(closes[0]["tile_id"], "first");
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: "d1".into(),
            ..Profile::default()
        },
        desktops: vec![desktop("d1", "a", "Review", vec![second])],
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
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: "d1".into(),
            ..Profile::default()
        },
        desktops: vec![desktop("d1", "a", "Review", vec![])],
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
fn in_desktop_flow_the_automations_section_holds_the_automations_queue_and_a_joining_run_sits_in_desktops()
 {
    use super::super::sidebar::{desktop, pane, state};
    let mut work = desktop("work", "a", "Work", vec![pane("work", "p-work", "manual")]);
    work.shortcut_slot = Some(1);
    let sessions = vec![
        session("manual", "working"),
        run("run", "r1", None),
        delegated("delegate", "run", Some(10)),
        joining("joining", None),
        Session {
            dispatcher_session_id: Some("joining".into()),
            ..session("joining-delegate", "working")
        },
    ];
    let world = World::start(Daemon::scripted().state(state(
        sessions,
        vec![
            work,
            desktop("runs", "b", "Review", vec![pane("runs", "p-run", "run")]),
            desktop(
                "delegates",
                "c",
                "Review delegate",
                vec![pane("delegates", "p-delegate", "delegate")],
            ),
            desktop(
                "joins",
                "d",
                "Sheriff",
                vec![
                    pane("joins", "p-joining", "joining"),
                    pane("joins", "p-joining-delegate", "joining-delegate"),
                ],
            ),
        ],
    )));
    assert!(!has(&world, "sidebar.desktop.runs"));
    assert!(
        !has(&world, "sidebar.desktop.delegates"),
        "a delegate of a run in the automations queue sits in the Automations section"
    );
    assert!(has(&world, "sidebar.session.delegate"));
    assert!(
        has(&world, "sidebar.desktop.joins"),
        "a run that joins the queue and its delegate sit in Desktops"
    );
    assert!(
        world
            .screen()
            .get(Target::key("sidebar.automations.needing"))
            .name
            .is_some_and(|n| n.starts_with("1 waiting"))
    );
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
