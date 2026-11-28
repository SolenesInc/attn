use std::time::Duration;

use attn_protocol::{
    DesktopPane, InitialStateMessage, LaunchStep, Session, SessionLaunch,
    SessionStateChangedMessage,
};
use attn_testkit::{Daemon, Target, World};

use super::terminal::{pane, showing};

/// The wall clock when a world starts, which the daemon stamps a step's times with.
const STARTED: &str = "2026-11-12T09:00:00Z";

fn step(kind: &str, label: &str, state: &str) -> LaunchStep {
    LaunchStep {
        kind: kind.into(),
        label: label.into(),
        state: state.into(),
        started_at: (state != "pending").then(|| STARTED.into()),
        finished_at: (state == "done" || state == "failed")
            .then(|| "2026-11-12T09:00:00.150Z".into()),
        ..LaunchStep::default()
    }
}

fn running() -> SessionLaunch {
    SessionLaunch {
        steps: vec![
            step("harness", "Check Claude Code", "running"),
            step("terminal", "Start Claude Code", "pending"),
        ],
    }
}

fn failed() -> SessionLaunch {
    SessionLaunch {
        steps: vec![
            step("harness", "Check Claude Code", "done"),
            LaunchStep {
                error: Some("claude: command not found".into()),
                ..step("terminal", "Start Claude Code", "failed")
            },
        ],
    }
}

fn session(launch: Option<SessionLaunch>) -> Session {
    Session {
        id: "s1".into(),
        label: "shop".into(),
        agent: "claude".into(),
        directory: "/Users/me/src/shop".into(),
        state: "launching".into(),
        profile_id: "work".into(),
        launch,
        ..Session::default()
    }
}

fn launching_pane() -> DesktopPane {
    DesktopPane {
        session_id: "s1".into(),
        ..pane("t1", "r1")
    }
}

fn state(launch: SessionLaunch) -> InitialStateMessage {
    InitialStateMessage {
        sessions: Some(vec![session(Some(launch))]),
        ..showing(vec![launching_pane()], "daemon-1")
    }
}

fn open(launch: SessionLaunch) -> World {
    let mut world = World::start(Daemon::scripted().state(state(launch)));
    world.open_desktop();
    world
}

fn drawn(world: &World, key: &str) -> bool {
    world
        .runtime()
        .elements()
        .iter()
        .any(|e| e.key.as_deref() == Some(key))
}

/// What the app asked of terminal r1's PTY.
fn terminal_traffic(world: &World) -> Vec<String> {
    world
        .daemon
        .sent()
        .iter()
        .filter(|r| {
            [
                "attach_session",
                "pty_resize",
                "pty_input",
                "terminal_focus",
            ]
            .contains(&r["cmd"].as_str().unwrap_or_default())
        })
        .map(|r| r["cmd"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn a_launching_tile_is_quiet_for_a_second_then_lists_its_steps_and_never_touches_the_terminal() {
    let mut world = open(running());
    assert!(drawn(&world, "launch.s1"), "the pane draws its launch tile");
    assert!(
        !drawn(&world, "terminal.r1"),
        "no terminal slot while the launch runs"
    );
    assert!(
        !drawn(&world, "launch.s1.steps"),
        "quiet on its first frame"
    );
    assert!(
        world.runtime_rests_for(Duration::from_millis(900)),
        "nothing draws while the tile is quiet"
    );

    world.advance(Duration::from_millis(900));
    assert!(!drawn(&world, "launch.s1.steps"), "still quiet at 0.9 s");

    world.advance(Duration::from_millis(200));
    assert!(drawn(&world, "launch.s1.steps"), "the steps show after 1 s");
    assert!(drawn(&world, "launch.s1.step.0"));
    assert!(drawn(&world, "launch.s1.step.1"));
    assert!(!drawn(&world, "launch.s1.failed"));

    world.gesture(|app| app.type_text("ls"));
    assert_eq!(terminal_traffic(&world), Vec::<String>::new());
}

#[test]
fn a_running_step_counts_its_time_once_a_second_and_nothing_draws_between() {
    let mut world = open(running());
    world.advance(Duration::from_millis(1100));
    let commits = world.runtime().stats.commits;
    assert!(
        !world.runtime_rests_for(Duration::from_millis(1000)),
        "the running step's time wakes the window within a second"
    );
    assert!(
        world.runtime_rests_for(Duration::from_millis(100)),
        "and nothing draws until then"
    );
    world.advance(Duration::from_secs(3));
    let ticks = world.runtime().stats.commits - commits;
    assert!(
        (1..=3).contains(&ticks),
        "{ticks} view runs over 3 s of a running step"
    );
}

#[test]
fn a_failed_step_shows_at_once_with_retry_and_close_and_rests() {
    let mut world = open(failed());
    assert!(
        drawn(&world, "launch.s1.steps"),
        "a failure shows without the quiet second"
    );
    assert!(drawn(&world, "launch.s1.failed"));
    assert!(drawn(&world, "launch.s1.retry"));
    assert!(drawn(&world, "launch.s1.close"));
    assert!(
        world.runtime_rests_for(Duration::from_secs(60)),
        "a failed tile draws nothing until something changes"
    );

    world.gesture(|app| app.click(Target::key("launch.s1.retry")));
    let retries = world.daemon.sent_of("retry_launch");
    assert_eq!(retries.len(), 1);
    assert_eq!(retries[0]["session_id"], "s1");

    world.gesture(|app| app.click(Target::key("launch.s1.close")));
    let closes = world.daemon.sent_of("unregister");
    assert_eq!(closes.len(), 1);
    assert_eq!(closes[0]["id"], "s1");
    assert_eq!(terminal_traffic(&world), Vec::<String>::new());
}

#[test]
fn enter_retries_and_escape_closes_the_failed_launch_that_holds_the_keys() {
    let mut world = open(failed());
    world.gesture(|app| app.press("enter"));
    assert_eq!(world.daemon.sent_of("retry_launch").len(), 1);
    world.gesture(|app| app.press("escape"));
    assert_eq!(world.daemon.sent_of("unregister").len(), 1);
    assert!(world.daemon.sent_of("pty_input").is_empty());
}

#[test]
fn the_terminal_replaces_the_tile_and_attaches_when_the_launch_ends() {
    let mut world = open(running());
    world.advance(Duration::from_millis(1100));
    assert!(world.daemon.sent_of("attach_session").is_empty());

    world.daemon.emit(SessionStateChangedMessage {
        session: session(None),
        ..SessionStateChangedMessage::new()
    });
    world.settle();

    assert!(!drawn(&world, "launch.s1"));
    assert!(drawn(&world, "terminal.r1"));
    let attaches = world.daemon.sent_of("attach_session");
    assert_eq!(attaches.len(), 1, "{attaches:?}");
    assert_eq!(attaches[0]["id"], "r1");
    assert_eq!(
        attaches[0]["attach_policy"], "same_app_remount",
        "the first attach replays what the terminal printed before the app heard it started"
    );
}

#[test]
fn after_an_app_restart_mid_launch_the_tile_comes_back_from_the_initial_state() {
    let shared = tempfile::tempdir().expect("the app's data folder");
    let mut first = World::start_with_data_dir(
        Daemon::scripted().state(state(running())),
        shared.path().to_path_buf(),
    );
    first.open_desktop();
    first.advance(Duration::from_millis(1100));
    assert!(drawn(&first, "launch.s1.steps"));
    drop(first);

    let mut world = World::start_with_data_dir(
        Daemon::scripted().state(state(running())),
        shared.path().to_path_buf(),
    );
    world.open_desktop();
    assert!(drawn(&world, "launch.s1"));
    assert!(
        !drawn(&world, "launch.s1.steps"),
        "quiet again after the restart"
    );
    world.advance(Duration::from_millis(1100));
    assert!(drawn(&world, "launch.s1.steps"));
    assert!(world.daemon.sent_of("attach_session").is_empty());
}
