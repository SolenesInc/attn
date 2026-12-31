use std::time::Duration;

use attn_protocol::{
    Desktop, DesktopPane, GetRepoInfoResultMessage, InitialStateMessage, LaunchStep,
    LaunchWorktree, Profile, ProfileArrangementChangedMessage, ProfileID,
    RecentLocationsResultMessage, RepoInfo, RepositoriesReadResultMessage, Session, SessionLaunch,
    SessionStateChangedMessage, SpawnResultMessage, Worktree,
};
use attn_testkit::{Answer, Daemon, Target, World, message, tree};

use super::terminal::{desktop, pane, profile, showing};

/// The wall clock when a world starts, which the daemon stamps a step's times with.
const STARTED: &str = "2026-11-12T09:00:00Z";

fn step(kind: &str, label: &str, state: &str) -> LaunchStep {
    LaunchStep {
        kind: attn_protocol::LaunchStepKind::from_wire(kind),
        label: label.into(),
        state: attn_protocol::LaunchStepState::from_wire(state),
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
        ..SessionLaunch::default()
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
        ..SessionLaunch::default()
    }
}

fn session(launch: Option<SessionLaunch>) -> Session {
    Session {
        id: attn_protocol::SessionID::new("s1"),
        label: "shop".into(),
        agent: "claude".into(),
        directory: "/Users/me/src/shop".into(),
        state: attn_protocol::SessionState::Launching,
        profile_id: ProfileID::new("work"),
        launch,
        ..Session::default()
    }
}

fn launching_pane() -> DesktopPane {
    DesktopPane {
        session_id: attn_protocol::SessionID::new("s1"),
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

/// The failed `launch` of a session the daemon moved into `worktree` on `host`.
fn failed_in_worktree(launch: SessionLaunch, worktree: &str, host: Option<&str>) -> World {
    let mut state = state(launch);
    let failed = &mut state.sessions.as_mut().unwrap()[0];
    failed.directory = worktree.into();
    failed.host = host.map(Into::into);
    let mut world = World::start(Daemon::scripted().state(state));
    world.open_desktop();
    world
}

/// A failed launch in shop that moved into a worktree it did not make here, such as one it adopted
/// or one on an outpost, so the daemon names no `made_worktree`.
fn failed_in_shop() -> SessionLaunch {
    SessionLaunch {
        cwd: Some(SHOP.into()),
        ..failed()
    }
}

#[test]
fn t_opens_a_terminal_beside_the_failed_launch_on_its_host_in_the_worktree_it_moved_into() {
    let remote = "/home/me/src/shop--fix-login";
    let mut world = failed_in_worktree(failed_in_shop(), remote, Some("studio"));

    world.gesture(|app| app.press("t"));

    let spawned = world.daemon.sent_of("spawn_session");
    assert_eq!(spawned.len(), 1, "{spawned:?}");
    assert_eq!(spawned[0]["agent"], "shell");
    assert_eq!(spawned[0]["cwd"], remote, "not the repository it asked for");
    assert_eq!(spawned[0]["host"], "studio");
    assert_eq!(spawned[0]["placement"]["anchor_pane_id"], "t1");
    assert!(drawn(&world, "launch.s1.failed"), "the failed launch stays");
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
fn a_step_failing_in_the_quiet_second_shows_at_once_rests_and_retries_or_closes_by_key_or_button() {
    let mut world = open(running());
    world.advance(Duration::from_millis(300));
    assert!(!drawn(&world, "launch.s1.steps"));

    world.daemon.emit(SessionStateChangedMessage {
        session: session(Some(failed())),
        ..SessionStateChangedMessage::new()
    });
    world.settle();

    assert!(
        drawn(&world, "launch.s1.steps"),
        "a failure shows without the quiet second"
    );
    assert!(drawn(&world, "launch.s1.failed"));
    assert!(drawn(&world, "launch.s1.retry"));
    assert!(drawn(&world, "launch.s1.close"));
    world.advance(Duration::from_secs(1));
    assert!(
        world.runtime_rests_for(Duration::from_secs(60)),
        "a failed tile draws nothing until something changes"
    );

    world.gesture(|app| app.press("enter"));
    assert_eq!(world.daemon.sent_of("retry_launch").len(), 1);
    world.gesture(|app| app.press("escape"));
    let closes = world.daemon.sent_of("unregister");
    assert_eq!(closes.len(), 1);
    assert_eq!(closes[0]["id"], "s1");

    world.gesture(|app| app.click(Target::key("launch.s1.retry")));
    let retries = world.daemon.sent_of("retry_launch");
    assert_eq!(retries.len(), 2);
    assert_eq!(retries[0]["session_id"], "s1");
    assert_eq!(retries[1]["session_id"], "s1");

    world.gesture(|app| app.click(Target::key("launch.s1.close")));
    let closes = world.daemon.sent_of("unregister");
    assert_eq!(closes.len(), 2);
    assert_eq!(closes[1]["id"], "s1");
    assert_eq!(terminal_traffic(&world), Vec::<String>::new());
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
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
    world.advance(Duration::from_secs(1));
    assert!(
        world.runtime_is_at_rest(),
        "the tile's last tick passes and nothing wakes again"
    );
}

const SHOP: &str = "/Users/me/src/shop";

/// A new worktree of shop whose worktree step failed, asked to start from shop's current branch.
fn failed_worktree() -> SessionLaunch {
    SessionLaunch {
        steps: vec![
            step("repository", "Read shop", "done"),
            LaunchStep {
                error: Some("a branch named 'fix-login' already exists".into()),
                ..step("worktree", "Create worktree fix-login from topic", "failed")
            },
            step("terminal", "Start Claude Code", "pending"),
        ],
        cwd: Some(SHOP.into()),
        worktree: Some(LaunchWorktree {
            branch: "fix-login".into(),
            starting_from: Some("topic".into()),
            ..LaunchWorktree::default()
        }),
        made_worktree: None,
        repository: None,
    }
}

/// The failed launch's tile beside nothing else, and
/// shop on `topic`, defaulting to `origin/main`. Starts are held.
fn changing() -> World {
    changing_with(vec![])
}

/// As [`changing`], with shop's `worktrees`.
fn changing_with(worktrees: Vec<Worktree>) -> World {
    changing_from(failed_worktree(), worktrees)
}

/// The tile of the failed `launch` beside nothing else, and shop with `worktrees`.
fn changing_from(launch: SessionLaunch, worktrees: Vec<Worktree>) -> World {
    let daemon = Daemon::scripted().state(state(launch));
    daemon.on("get_repo_info", move |_| {
        message(GetRepoInfoResultMessage {
            success: true,
            info: Some(RepoInfo {
                repo: SHOP.into(),
                current_branch: "topic".into(),
                default_branch: "origin/main".into(),
                worktrees: worktrees.clone(),
                ..RepoInfo::default()
            }),
            ..GetRepoInfoResultMessage::new()
        })
    });
    daemon.answer_in_turn("spawn_session", [Answer::Hold]);
    let mut world = World::start(daemon);
    world.open_desktop();
    world
}

fn highlighted_destination(world: &World) -> Option<String> {
    world
        .screen()
        .all(Target::role("list-box-option"))
        .into_iter()
        .find(|n| n.is("selected"))
        .and_then(|n| n.name)
}

#[test]
fn change_opens_the_launcher_filled_from_the_failed_launch_and_its_start_closes_it_once_placed() {
    let mut world = changing();
    assert!(drawn(&world, "launch.s1.change"));

    world.gesture(|app| app.click(Target::key("launch.s1.change")));

    assert_eq!(world.daemon.sent_of("get_repo_info")[0]["repo"], SHOP);
    assert_eq!(
        world
            .screen()
            .get(Target::key("new-session.path.field"))
            .value
            .as_deref(),
        Some("fix-login"),
        "the worktree's name is typed in the Where list"
    );
    assert_eq!(
        highlighted_destination(&world).as_deref(),
        Some("from topic")
    );
    assert!(
        world
            .screen()
            .find(Target::role("radio-button").name("Claude Code"))
            .is_some_and(|n| n.is("checked"))
    );

    world.gesture(|app| app.type_text("-2"));
    world.gesture(|app| app.press("enter"));

    let spawned = world.daemon.sent_of("spawn_session");
    assert_eq!(spawned.len(), 1);
    let started = &spawned[0];
    assert_eq!(started["cwd"], SHOP);
    assert_eq!(started["agent"], "claude");
    assert_eq!(started["worktree"]["branch"], "fix-login-2");
    assert_eq!(started["worktree"]["starting_from"], "topic");
    assert_eq!(started["placement"]["desktop_id"], "d1");
    assert_eq!(started["placement"]["anchor_pane_id"], "t1");
    assert!(world.screen().find(Target::key("new-session")).is_none());
    assert!(
        world.daemon.sent_of("unregister").is_empty(),
        "the failed session stays until the new one is placed beside it"
    );

    let id = attn_protocol::SessionID::new(started["id"].as_str().unwrap());
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: profile(),
        desktops: vec![desktop(vec![
            launching_pane(),
            DesktopPane {
                session_id: id,
                ..pane("t2", "r2")
            },
        ])],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();

    let closes = world.daemon.sent_of("unregister");
    assert_eq!(closes.len(), 1);
    assert_eq!(closes[0]["id"], "s1");
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn change_to_another_harness_in_the_worktree_the_failed_launch_made_goes_on_with_that_launch() {
    let made = format!("{SHOP}--fix-login");
    let launch = SessionLaunch {
        steps: vec![
            step("repository", "Read shop", "done"),
            step("worktree", "Create worktree fix-login from topic", "done"),
            LaunchStep {
                error: Some("npm install failed".into()),
                ..step(
                    "worktree_hook",
                    "Run deps after creating the worktree",
                    "failed",
                )
            },
            step("terminal", "Start Claude Code", "pending"),
        ],
        made_worktree: Some(made.clone()),
        ..failed_worktree()
    };
    let mut world = changing_from(
        launch,
        vec![Worktree {
            path: made,
            branch: "fix-login".into(),
            main_repo: SHOP.into(),
            ..Worktree::default()
        }],
    );
    world.gesture(|app| app.press("c"));
    world.gesture(|app| app.press("alt+2"));

    world.gesture(|app| app.press("enter"));

    assert!(
        world.daemon.sent_of("spawn_session").is_empty(),
        "no second start makes or enters the worktree"
    );
    let retried = world.daemon.sent_of("retry_launch");
    assert_eq!(
        retried.len(),
        1,
        "the failed launch goes on with the new harness"
    );
    assert_eq!(retried[0]["session_id"], "s1");
    assert_eq!(retried[0]["choices"]["agent"], "codex", "{}", retried[0]);
    assert!(world.screen().find(Target::key("new-session")).is_none());
    assert!(world.daemon.sent_of("unregister").is_empty());
}

#[test]
fn change_on_a_failed_chat_opens_on_its_harness_and_goes_on_with_another_that_runs_in_a_chat() {
    change_a_failed_chat("clis_first", ["opencode", "OpenCode"], ["pi", "Pi"]);
    change_a_failed_chat("chats", ["claude", "Claude Code"], ["codex", "Codex"]);
    change_a_failed_chat("clis", ["claude", "Claude Code"], ["codex", "Codex"]);
}

fn change_a_failed_chat(lists: &str, failed: [&str; 2], other: [&str; 2]) {
    let made = format!("{SHOP}--fix-login");
    let mut initial = state(SessionLaunch {
        made_worktree: Some(made.clone()),
        ..failed_worktree()
    });
    for session in initial.sessions.iter_mut().flatten() {
        session.agent = failed[0].into();
        session.kind = attn_protocol::SessionKind::Chat;
    }
    (initial.settings.get_or_insert_default()).insert("launcher_lists".into(), lists.into());
    let daemon = Daemon::scripted().state(initial);
    let mut harnesses = attn_testkit::built_in_harnesses();
    for chat in harnesses.iter_mut().filter_map(|h| h.chat.as_mut()) {
        chat.offered = true;
    }
    for (id, name) in [("opencode", "OpenCode"), ("pi", "Pi")] {
        harnesses.push(attn_protocol::Harness {
            id: id.into(),
            name: name.into(),
            chat: Some(attn_protocol::HarnessAdapter {
                installation: attn_protocol::HarnessInstallation::Installed,
                offered: true,
                ..attn_protocol::HarnessAdapter::default()
            }),
            ..attn_protocol::Harness::default()
        });
    }
    daemon.set_harnesses(harnesses);
    daemon.on("get_repo_info", move |_| {
        message(GetRepoInfoResultMessage {
            success: true,
            info: Some(RepoInfo {
                repo: SHOP.into(),
                current_branch: "topic".into(),
                default_branch: "origin/main".into(),
                worktrees: vec![Worktree {
                    path: made.clone(),
                    branch: "fix-login".into(),
                    main_repo: SHOP.into(),
                    ..Worktree::default()
                }],
                ..RepoInfo::default()
            }),
            ..GetRepoInfoResultMessage::new()
        })
    });
    let mut world = World::start(daemon);
    world.open_desktop();

    world.gesture(|app| app.press("c"));
    let checked = |world: &World, name: &str| {
        (world.screen().find(Target::role("radio-button").name(name)))
            .is_some_and(|n| n.is("checked"))
    };
    assert!(checked(&world, failed[1]));
    if lists != "chats" {
        let sides = |world: &World| {
            ["terminal", "chat"].map(|kind| {
                let side = Target::key(format!("new-session.runs.{kind}"));
                world.screen().find(side).map(|n| n.is("checked"))
            })
        };
        assert_eq!(sides(&world), [Some(false), Some(true)], "{lists}");
        world.gesture(|app| app.press("alt+c"));
        assert_eq!(sides(&world), [Some(true), Some(false)], "{lists}");
        world.gesture(|app| app.press("alt+c"));
        assert_eq!(sides(&world), [Some(false), Some(true)], "{lists}");
    }
    world.gesture(|app| app.click(Target::role("radio-button").name(other[1])));
    assert!(checked(&world, other[1]));
    world.gesture(|app| app.press("enter"));

    assert!(world.daemon.sent_of("spawn_session").is_empty());
    let retried = world.daemon.sent_of("retry_launch");
    assert_eq!(retried.len(), 1);
    assert_eq!(retried[0]["choices"]["agent"], other[0], "{}", retried[0]);
}

#[test]
fn a_refused_change_leaves_the_failed_launch_to_try_again() {
    let mut world = changing();
    world.gesture(|app| app.press("c"));
    assert!(world.screen().find(Target::key("new-session")).is_some());

    world.gesture(|app| app.type_text("-2"));
    world.gesture(|app| app.press("enter"));
    let refused = world.daemon.sent_of("spawn_session").remove(0);
    world.daemon.reply_to(
        &refused,
        message(SpawnResultMessage {
            id: attn_protocol::SessionID::new(refused["id"].as_str().unwrap()),
            success: false,
            error: Some("unknown agent \"claude\"".into()),
            ..SpawnResultMessage::new()
        }),
    );
    world.settle();

    assert!(world.daemon.sent_of("unregister").is_empty());
    assert!(drawn(&world, "launch.s1.failed"));
}

#[test]
fn a_launching_tile_on_another_desktop_does_not_tick_while_hidden() {
    let mut initial = state(running());
    initial.sessions.as_mut().unwrap().push(Session {
        id: attn_protocol::SessionID::new("s2"),
        label: "idle".into(),
        agent: "claude".into(),
        state: attn_protocol::SessionState::Idle,
        directory: SHOP.into(),
        profile_id: ProfileID::new("work"),
        ..Session::default()
    });
    initial.desktops.as_mut().unwrap().push(Desktop {
        id: "d2".into(),
        name: "Two".into(),
        profile_id: ProfileID::new("work"),
        shortcut_slot: Some(2),
        order_key: "2".into(),
        active_pane_id: "t2".into(),
        tree_json: tree::pane("t2").to_string(),
        panes: vec![DesktopPane {
            desktop_id: "d2".into(),
            pane_id: "t2".into(),
            runtime_id: attn_protocol::TerminalID::new("r2"),
            session_id: attn_protocol::SessionID::new("s2"),
            kind: attn_protocol::LayoutPaneKind::Agent,
            title: "idle".into(),
        }],
        ..Desktop::default()
    });
    let mut world = World::start(Daemon::scripted().state(initial));
    world.open_desktop();
    world.advance(Duration::from_millis(1100));
    assert!(drawn(&world, "launch.s1.steps"));

    world.daemon.emit(attn_protocol::ProfilesChangedMessage {
        profiles: vec![Profile {
            current_desktop_id: "d2".into(),
            ..profile()
        }],
        ..attn_protocol::ProfilesChangedMessage::new()
    });
    world.settle();
    world.advance(Duration::from_secs(1));
    assert!(
        world.runtime_rests_for(Duration::from_secs(5)),
        "launching tile on non-drawn desktop d1 must not keep ticking while d2 is shown"
    );
}

#[test]
fn a_launching_tile_stops_ticking_when_obscured_by_a_fullscreen_layer_or_hidden() {
    let mut world = World::start(Daemon::scripted().state(state(running())));
    world.open_desktop();
    world.advance(Duration::from_millis(1100));
    assert!(drawn(&world, "launch.s1.steps"));

    world.gesture(|app| {
        app.update(|state, tx| {
            attn_app::dispatch(state, attn_app::Action::NotebookOpenFullscreen, tx);
        })
    });
    world.advance(Duration::from_secs(1));
    assert!(
        world.runtime_rests_for(Duration::from_secs(5)),
        "launching tile under fullscreen notebook must not keep ticking"
    );

    world.gesture(|app| app.press("escape"));
    world.settle();
    world.cover(true);
    world.advance(Duration::from_secs(1));
    assert!(
        world.runtime_rests_for(Duration::from_secs(5)),
        "launching tile in a hidden window must not keep ticking"
    );
}

#[test]
fn change_on_a_failed_routed_start_of_one_repository_starts_the_repository_typed_instead() {
    let launch = SessionLaunch {
        steps: vec![
            step("harness", "Check Claude Code", "done"),
            LaunchStep {
                error: Some("git clone: repository not found".into()),
                ..step("repository", "Cloning shop", "failed")
            },
            step("terminal", "Start Claude Code", "pending"),
        ],
        cwd: Some(attn_protocol::SavedPath::default()),
        repository: Some("github.com/acme/shop".into()),
        ..SessionLaunch::default()
    };
    let mut state = state(launch);
    for session in state.sessions.iter_mut().flatten() {
        session.directory = attn_protocol::SavedPath::default();
    }
    state.settings = Some([("new_session_agent".to_owned(), "claude".to_owned())].into());
    let daemon = Daemon::scripted().state(state);
    daemon
        .on("get_recent_locations", |_| {
            message(RecentLocationsResultMessage {
                success: true,
                ..RecentLocationsResultMessage::new()
            })
        })
        .on("repositories_read", |r| {
            message(RepositoriesReadResultMessage {
                request_id: r["request_id"].as_str().unwrap_or_default().into(),
                success: true,
                ..RepositoriesReadResultMessage::new()
            })
        })
        .answer_in_turn("spawn_session", [Answer::Hold]);
    let mut world = World::start(daemon);
    world.open_desktop();

    world.gesture(|app| app.click(Target::key("launch.s1.change")));
    world.gesture(|app| app.press("mod+a"));
    world.gesture(|app| app.type_text("acme/calc"));
    world.gesture(|app| app.press("enter"));

    assert!(
        world.daemon.sent_of("retry_launch").is_empty(),
        "another repository is a new start, not a retry of shop"
    );
    let spawned = world.daemon.sent_of("spawn_session");
    assert_eq!(spawned.len(), 1);
    assert_eq!(spawned[0]["repository"], "github.com/acme/calc");
}
