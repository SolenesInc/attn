use std::sync::{Arc, Mutex};

use attn_protocol::{
    DeleteWorktreeResultMessage, InitialStateMessage, InstallCodexUpdateResultMessage,
    Notification, NotificationAction, NotificationListResultMessage, NotificationsUpdatedMessage,
    Profile, ProfileArrangementChangedMessage, ProfileID, SavedWorktree, SessionReopenResult,
    SessionReopenResultMessage, TaskRetryResultMessage, Worktree, WorktreeKeepResultEvent,
    WorktreeListResult, WorktreeListResultEvent, WorktreeRecovery,
};
use attn_testkit::{Answer, Request, Target, World, message};
use rune::{Key, KeyEvent, Mods};

use super::queue::{ago, one_desktop};
use super::sidebar::{desktop, session};

const PANEL: &str = "notifications.panel";
const BELL: &str = "titlebar.notifications";
const STRIP: &str = "sidebar.critical";

fn notification(id: &str, severity: &str, title: &str) -> Notification {
    Notification {
        id: id.into(),
        kind: "task_failed".into(),
        severity: attn_protocol::NotificationSeverity::from_wire(severity),
        title: title.into(),
        body: "body".into(),
        created_at: "2026-08-15T09:00:00Z".into(),
        ..Notification::default()
    }
}

fn read(mut n: Notification) -> Notification {
    n.read_at = "2026-08-15T09:05:00Z".into();
    n
}

fn acting(mut n: Notification, actions: &[(&str, &str, &str)]) -> Notification {
    n.actions = Some(
        actions
            .iter()
            .map(|(kind, label, target)| NotificationAction {
                kind: (*kind).into(),
                label: (*label).into(),
                target_id: (*target).into(),
                ..NotificationAction::default()
            })
            .collect(),
    );
    n
}

type Feed = Arc<Mutex<Vec<Notification>>>;

fn listed(request: &Request, feed: &[Notification]) -> serde_json::Value {
    let critical: Vec<&Notification> = feed
        .iter()
        .filter(|n| {
            n.read_at.is_empty() && n.severity == attn_protocol::NotificationSeverity::Critical
        })
        .collect();
    message(NotificationListResultMessage {
        request_id: request["request_id"].as_str().unwrap().into(),
        success: true,
        notifications: Some(feed.to_vec()),
        unread_count: feed.iter().filter(|n| n.read_at.is_empty()).count() as i64,
        unread_critical_count: critical.len() as i64,
        critical_title: critical.first().map(|n| n.title.clone()),
        ..NotificationListResultMessage::new()
    })
}

/// An app whose daemon lists `feed` for each `notification_list`, and changes nothing on its own.
fn start_on(state: InitialStateMessage, feed: Vec<Notification>) -> (World, Feed) {
    let feed: Feed = Arc::new(Mutex::new(feed));
    let daemon = super::palette::daemon(state, vec![]);
    let lists = feed.clone();
    daemon.on("notification_list", move |r| {
        listed(r, &lists.lock().unwrap())
    });
    daemon.on("notification_mark_read", |_| ());
    (World::start(daemon), feed)
}

fn start(feed: Vec<Notification>) -> World {
    start_on(one_desktop(vec![session("s1", "idle")]), feed).0
}

fn click(world: &mut World, key: &str) {
    let key = key.to_owned();
    world.gesture(|app| app.click(Target::key(key)));
}

fn open(world: &mut World) {
    click(world, BELL);
    assert!(has(world, PANEL));
}

fn has(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn name(world: &World, key: &str) -> String {
    world
        .screen()
        .get(Target::key(key))
        .name
        .unwrap_or_default()
}

fn value(world: &World, key: &str) -> String {
    world
        .screen()
        .get(Target::key(key))
        .value
        .unwrap_or_default()
}

fn disabled(world: &World, key: &str) -> bool {
    world
        .screen()
        .get(Target::key(key))
        .states
        .iter()
        .any(|s| s == "disabled")
}

fn words(world: &World, key: &str) -> Vec<String> {
    world
        .screen()
        .descendants(Target::key(key))
        .into_iter()
        .filter_map(|n| n.name)
        .collect()
}

fn row(id: &str) -> String {
    format!("notifications.row.{id}")
}

fn expand(world: &mut World, id: &str) {
    click(world, &format!("{}.head", row(id)));
}

fn broadcast(world: &mut World, unread: i64, critical: i64, title: Option<&str>) {
    world.daemon.emit(NotificationsUpdatedMessage {
        unread_count: unread,
        unread_critical_count: critical,
        critical_title: title.map(str::to_owned),
        ..NotificationsUpdatedMessage::new()
    });
    world.settle();
}

fn escape(world: &mut World) {
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        })
    });
}

#[test]
fn the_critical_strip_follows_the_broadcast_and_opens_the_panel() {
    let mut world = start(vec![]);
    assert!(!has(&world, STRIP));

    broadcast(&mut world, 1, 1, Some("Plugin stopped"));
    assert_eq!(value(&world, STRIP), "");
    assert_eq!(
        name(&world, STRIP),
        "1 unread critical notification: Plugin stopped. Open notifications."
    );

    broadcast(&mut world, 3, 3, Some("Ticket sync failed"));
    assert_eq!(
        name(&world, STRIP),
        "3 unread critical notifications, newest: Ticket sync failed. Open notifications."
    );
    assert_eq!(value(&world, STRIP), "3");

    broadcast(&mut world, 1, 1, Some(""));
    assert_eq!(
        name(&world, STRIP),
        "1 unread critical notification: Critical notification. Open notifications."
    );

    click(&mut world, STRIP);
    assert!(has(&world, PANEL));
    escape(&mut world);
    assert!(!has(&world, PANEL));

    broadcast(&mut world, 2, 0, None);
    assert!(!has(&world, STRIP));
    assert_eq!(value(&world, BELL), "2");
}

#[test]
fn a_failure_shows_its_evidence_and_only_the_actions_the_daemon_supplied() {
    let mut failed = notification("failed", "warning", "Couldn't update activity");
    failed.body = "legacy impact".into();
    failed.trigger = "New output triggered a Home activity summary.".into();
    failed.impact = "The Home activity summary may be stale.".into();
    failed.cause = "The agent process exited with status 2.".into();
    failed.diagnostic = "stderr: authentication failed".into();
    let failed = acting(
        failed,
        &[
            ("open_session", "Open session", "s1"),
            ("retry_task", "Retry", "task-1"),
            ("unknown_kind", "Do something new", "x"),
        ],
    );
    let mut world = start(vec![failed]);
    world.daemon.answer_in_turn("task_retry", [Answer::Hold]);
    open(&mut world);
    assert_eq!(
        name(&world, &format!("{}.preview", row("failed"))),
        "The Home activity summary may be stale."
    );

    expand(&mut world, "failed");
    let marked = world.daemon.sent_of("notification_mark_read");
    assert_eq!(marked.len(), 1);
    assert_eq!(marked[0]["notification_id"], "failed");
    let detail = words(&world, &format!("{}.detail", row("failed")));
    for fact in [
        "New output triggered a Home activity summary.",
        "The Home activity summary may be stale.",
        "The agent process exited with status 2.",
    ] {
        assert!(detail.contains(&fact.to_owned()), "{fact} in {detail:?}");
    }
    assert!(!detail.contains(&"stderr: authentication failed".to_owned()));
    click(&mut world, &format!("{}.diagnostic", row("failed")));
    let detail = words(&world, &format!("{}.detail", row("failed")));
    assert!(detail.contains(&"stderr: authentication failed".to_owned()));
    assert!(!has(&world, &format!("{}.action.2", row("failed"))));

    let retry = format!("{}.action.1", row("failed"));
    click(&mut world, &retry);
    let retries = world.daemon.sent_of("task_retry");
    assert_eq!(retries.len(), 1);
    assert_eq!(retries[0]["task_id"], "task-1");
    assert_eq!(name(&world, &retry), "Retrying…");
    assert!(disabled(&world, &retry));
    world.daemon.reply_to(
        &retries[0],
        TaskRetryResultMessage {
            success: true,
            ..TaskRetryResultMessage::new()
        },
    );
    world.settle();
    assert_eq!(name(&world, &retry), "Retry");

    click(&mut world, &format!("{}.action.0", row("failed")));
    assert!(!has(&world, PANEL));
    let shows = world.daemon.sent_of("desktop_show_session");
    assert_eq!(shows.last().unwrap()["session_id"], "s1");
}

#[test]
fn a_close_the_supervisor_made_says_why_and_its_resume_brings_the_agent_back_though_the_app_never_saw_the_close()
 {
    let mut closed = notification("supervisor_closed:docs", "info", "attn closed Docs pass");
    closed.kind = "supervisor_closed".into();
    closed.body =
        "It closed because its seed docs-pass was harvested. Nothing is lost: Resume brings it back."
            .into();
    let closed = acting(closed, &[("resume_session", "Resume", "docs")]);
    let mut world = start(vec![closed]);
    world
        .daemon
        .answer_in_turn("session_reopen", [Answer::Hold]);
    open(&mut world);
    assert_eq!(
        name(
            &world,
            &format!("{}.preview", row("supervisor_closed:docs"))
        ),
        "It closed because its seed docs-pass was harvested. Nothing is lost: Resume brings it back."
    );

    expand(&mut world, "supervisor_closed:docs");
    let resume = format!("{}.action.0", row("supervisor_closed:docs"));
    assert_eq!(name(&world, &resume), "Resume");
    click(&mut world, &resume);
    assert!(!has(&world, PANEL));
    let asked = world.daemon.sent_of("session_reopen");
    assert_eq!(asked.len(), 1);
    assert_eq!(
        (asked[0]["session_id"].as_str(), asked[0]["action"].as_str()),
        (Some("docs"), Some("reopen"))
    );
    world.daemon.reply_to(
        &asked[0],
        SessionReopenResultMessage {
            success: true,
            result: Some(SessionReopenResult {
                session_id: attn_protocol::SessionID::new("docs"),
                action: attn_protocol::SessionReopenAction::Reopen,
                ..SessionReopenResult::default()
            }),
            ..SessionReopenResultMessage::new()
        },
    );
    world.settle();
    let shows = world.daemon.sent_of("desktop_show_session");
    assert_eq!(shows.last().unwrap()["session_id"], "docs");
}

#[test]
fn a_codex_update_installs_on_the_current_desktop_and_shows_installing_until_it_finishes() {
    let codex = acting(
        notification("codex", "info", "Codex 0.163.0 is available"),
        &[("install_codex_update", "Install", "")],
    );
    let mut world = start(vec![codex]);
    world
        .daemon
        .answer_in_turn("install_codex_update", [Answer::Hold]);
    open(&mut world);
    expand(&mut world, "codex");

    let install = format!("{}.action.0", row("codex"));
    click(&mut world, &install);
    assert!(!has(&world, PANEL));
    let sent = world.daemon.sent_of("install_codex_update");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["desktop_id"], "d1");

    open(&mut world);
    expand(&mut world, "codex");
    assert_eq!(name(&world, &install), "Installing…");
    assert!(disabled(&world, &install));

    world.daemon.reply_to(
        &sent[0],
        InstallCodexUpdateResultMessage {
            success: true,
            profile_id: ProfileID::new("work"),
            ..InstallCodexUpdateResultMessage::new()
        },
    );
    world.settle();
    assert_eq!(name(&world, &install), "Install");
    assert!(!disabled(&world, &install));
}

#[test]
fn mark_all_read_marks_every_notification_and_the_broadcast_reads_the_feed_again() {
    let (mut world, feed) = start_on(
        one_desktop(vec![session("s1", "idle")]),
        vec![
            notification("a", "warning", "One"),
            notification("b", "info", "Two"),
        ],
    );
    open(&mut world);
    let lists = world.daemon.sent_of("notification_list").len();

    click(&mut world, "notifications.mark-all");
    let marked = world.daemon.sent_of("notification_mark_read");
    assert_eq!(marked.len(), 1);
    assert!(marked[0].get("notification_id").is_none());

    feed.lock()
        .unwrap()
        .iter_mut()
        .for_each(|n| *n = read(n.clone()));
    broadcast(&mut world, 0, 0, None);
    assert_eq!(world.daemon.sent_of("notification_list").len(), lists + 1);
    assert_eq!(value(&world, &row("a")), "warning");
    assert!(disabled(&world, "notifications.mark-all"));
    escape(&mut world);
    assert_eq!(value(&world, BELL), "0");
}

#[test]
fn another_profiles_feed_never_shows_while_the_new_one_loads_fails_or_is_read_again() {
    let (mut world, _) = start_on(
        one_desktop(vec![session("s1", "idle")]),
        vec![notification("conflict", "warning", "Default's conflict")],
    );
    open(&mut world);
    assert!(has(&world, &row("conflict")));
    escape(&mut world);

    let mut side = one_desktop(vec![]);
    side.selected_profile_id = Some(ProfileID::new("side"));
    side.profiles.as_mut().unwrap()[0].id = ProfileID::new("side");
    world.daemon.answer_hello_with(side);
    world
        .daemon
        .answer_in_turn("notification_list", [Answer::Hold, Answer::Hold]);
    world.reconnect();
    open(&mut world);

    assert_eq!(name(&world, "notifications.state"), "Loading…");
    assert!(!has(&world, &row("conflict")));
    let pending = world.daemon.sent_of("notification_list");
    world.daemon.reply_to(
        pending.last().unwrap(),
        NotificationListResultMessage {
            success: false,
            error: Some("temporary list failure".into()),
            ..NotificationListResultMessage::new()
        },
    );
    world.settle();
    assert_eq!(
        name(&world, "notifications.state"),
        "temporary list failure"
    );
    assert!(!has(&world, &row("conflict")));
    assert!(world.daemon.sent_of("notification_mark_read").is_empty());

    world.daemon.answer_in_turn(
        "notification_list",
        [Answer::Reply(message(NotificationListResultMessage {
            success: true,
            notifications: Some(vec![notification("side", "info", "Side's own")]),
            unread_count: 1,
            ..NotificationListResultMessage::new()
        }))],
    );
    click(&mut world, "notifications.retry");
    assert!(has(&world, &row("side")));
    assert!(!has(&world, &row("conflict")));
}

#[test]
fn an_open_panel_reads_the_feed_again_after_the_daemon_restarts() {
    let (mut world, feed) = start_on(
        one_desktop(vec![session("s1", "idle")]),
        vec![notification("old", "info", "Before the restart")],
    );
    open(&mut world);
    assert!(has(&world, &row("old")));

    *feed.lock().unwrap() = vec![notification("new", "warning", "After the restart")];
    world.reconnect();

    assert!(has(&world, PANEL));
    assert!(has(&world, &row("new")));
    assert!(!has(&world, &row("old")));
}

#[test]
fn tab_reaches_every_button_of_the_panel() {
    let failed = acting(
        notification("failed", "warning", "Couldn't update activity"),
        &[
            ("open_session", "Open session", "s1"),
            ("retry_task", "Retry", "task-1"),
        ],
    );
    let mut world = start(vec![failed, notification("b", "info", "Two")]);
    open(&mut world);
    expand(&mut world, "failed");

    assert_eq!(
        super::reach::unreached_by_tab(&mut world),
        Vec::<String>::new()
    );
}

const CLEANUP: &str = "worktree_sweep_start:home";
const LOGIN: &str = "/projects/attn--login";
const SEARCH: &str = "/projects/attn--search";
const PINNED: &str = "/projects/attn--pinned";

fn sweep_status(kept: bool) -> Option<String> {
    Some(if kept { "pinned" } else { "leaving" }.to_owned())
}

fn worktree(path: &str, kept: bool) -> Worktree {
    Worktree {
        path: path.into(),
        main_repo: "/projects/attn".into(),
        pinned: Some(kept),
        sweep_status: sweep_status(kept),
        ..Worktree::default()
    }
}

fn cleanup_of(machine: &str) -> Notification {
    let mut warning = acting(
        notification(CLEANUP, "warning", "Worktree cleanup"),
        &[("list_leaving_worktrees", "Show worktrees", machine)],
    );
    for action in warning.actions.iter_mut().flatten() {
        action.due_at = Some(ago(-3 * 24 * 60));
    }
    warning
}

fn worktrees_listed(result: WorktreeListResult) -> serde_json::Value {
    message(WorktreeListResultEvent {
        success: true,
        worktree_list_result: result,
        ..WorktreeListResultEvent::new()
    })
}

/// An app with the open cleanup warning of a machine whose cleanup is about to delete LOGIN and SEARCH and
/// whose user kept PINNED before. The daemon remembers each keep, and refuses to keep the `refused` path.
fn cleanup_warning(refused: Option<&'static str>) -> World {
    let held = Arc::new(Mutex::new(vec![
        worktree(LOGIN, false),
        worktree(SEARCH, false),
        worktree(PINNED, true),
    ]));
    let mut state = one_desktop(vec![session("s1", "idle")]);
    state.profiles.as_mut().unwrap().push(side_profile());
    let (mut world, _) = start_on(state, vec![cleanup_of("home")]);
    let listed = held.clone();
    world.daemon.on("worktree_list", move |_| {
        worktrees_listed(WorktreeListResult {
            worktrees: listed.lock().unwrap().clone(),
            ..WorktreeListResult::default()
        })
    });
    world.daemon.on("worktree_keep", move |r| {
        let path = r["path"].as_str().unwrap();
        let mut held = held.lock().unwrap();
        let worktree = held.iter_mut().find(|w| w.path == path).unwrap();
        let done = refused != Some(path);
        if done {
            let keep = r["keep"] == true;
            worktree.pinned = Some(keep);
            worktree.sweep_status = sweep_status(keep);
        }
        message(WorktreeKeepResultEvent {
            request_id: r["request_id"].as_str().map(str::to_owned),
            success: done,
            error: (!done).then(|| "the registry is locked".into()),
            worktrees: done.then(|| vec![worktree.clone()]),
            ..WorktreeKeepResultEvent::new()
        })
    });
    open(&mut world);
    expand(&mut world, CLEANUP);
    world
}

fn in_warning(part: &str) -> String {
    format!("{}.{part}", row(CLEANUP))
}

fn lists(world: &World, path: &str) -> bool {
    has(world, &in_warning(&format!("leaving.{path}")))
}

/// The paths and whether each was to be kept, in the order that the app asked.
fn keeps(world: &World) -> Vec<(String, bool)> {
    let asked = world.daemon.sent_of("worktree_keep");
    asked
        .iter()
        .map(|r| (r["path"].as_str().unwrap().to_owned(), r["keep"] == true))
        .collect()
}

#[test]
fn undo_takes_back_what_keep_all_kept_and_no_worktree_kept_before() {
    let mut world = cleanup_warning(None);
    assert!(lists(&world, LOGIN) && lists(&world, SEARCH) && !lists(&world, PINNED));

    click(&mut world, &in_warning("keep-all"));
    assert_eq!(name(&world, &in_warning("kept")), "Kept 2 worktrees.");
    assert!(!lists(&world, LOGIN) && !lists(&world, SEARCH));

    click(&mut world, &in_warning("undo"));
    assert!(lists(&world, LOGIN) && lists(&world, SEARCH));
    assert!(!has(&world, &in_warning("kept")) && !has(&world, &in_warning("undo")));
    assert_eq!(
        keeps(&world),
        [
            (LOGIN, true),
            (SEARCH, true),
            (LOGIN, false),
            (SEARCH, false)
        ]
        .map(|(path, keep)| (path.to_owned(), keep))
    );
}

#[test]
fn a_refused_keep_stays_listed_with_the_daemons_words_and_undo_leaves_it_alone() {
    let mut world = cleanup_warning(Some(SEARCH));

    click(&mut world, &in_warning("keep-all"));
    assert!(!lists(&world, LOGIN) && lists(&world, SEARCH));
    assert_eq!(
        name(&world, &in_warning("refused")),
        "the registry is locked"
    );
    assert_eq!(name(&world, &in_warning("kept")), "Kept 1 worktree.");
    assert_eq!(name(&world, &in_warning("keep-all")), "Keep worktree");

    click(&mut world, &in_warning("undo"));
    assert!(lists(&world, LOGIN) && lists(&world, SEARCH));
    assert!(!has(&world, &in_warning("refused")) && !has(&world, &in_warning("kept")));
    assert_eq!(
        keeps(&world),
        [(LOGIN, true), (SEARCH, true), (LOGIN, false)].map(|(path, keep)| (path.to_owned(), keep))
    );
}

fn side_profile() -> Profile {
    Profile {
        id: ProfileID::new("side"),
        name: "Side".into(),
        current_desktop_id: "side-1".into(),
        ..Profile::default()
    }
}

fn read_the_warning_in_the_other_profile(world: &mut World) {
    escape(world);
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: side_profile(),
        desktops: vec![desktop("side-1", "a", "", vec![])],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    open(world);
    expand(world, CLEANUP);
}

#[test]
fn what_keep_all_kept_in_one_profile_never_shows_in_the_warning_of_another() {
    let mut world = cleanup_warning(None);
    world
        .daemon
        .answer_in_turn("worktree_keep", [Answer::Hold, Answer::Hold]);
    click(&mut world, &in_warning("keep-all"));
    let asked = world.daemon.sent_of("worktree_keep");
    assert_eq!(asked.len(), 2);

    read_the_warning_in_the_other_profile(&mut world);
    for request in &asked {
        world.daemon.reply_to(
            request,
            WorktreeKeepResultEvent {
                success: true,
                worktrees: Some(vec![worktree(request["path"].as_str().unwrap(), true)]),
                ..WorktreeKeepResultEvent::new()
            },
        );
    }
    world.settle();

    assert!(lists(&world, LOGIN) && lists(&world, SEARCH));
    assert!(!has(&world, &in_warning("kept")) && !has(&world, &in_warning("undo")));
    assert_eq!(name(&world, &in_warning("keep-all")), "Keep all");
    assert!(!disabled(&world, &in_warning("keep-all")));
}

#[test]
fn a_list_that_one_profile_asked_for_never_shows_in_the_warning_of_another() {
    const THEIRS: &str = "/projects/attn--theirs";
    let leaving = |path: &str| {
        worktrees_listed(WorktreeListResult {
            worktrees: vec![worktree(path, false)],
            ..WorktreeListResult::default()
        })
    };
    let read_again = |world: &mut World| {
        expand(world, CLEANUP);
        expand(world, CLEANUP);
        world.daemon.sent_of("worktree_list").pop().unwrap()
    };
    let mut world = cleanup_warning(None);
    world.daemon.answer_in_turn("worktree_list", [Answer::Hold]);
    let asked = read_again(&mut world);

    let answers = [Answer::Reply(leaving(LOGIN)), Answer::Hold];
    world.daemon.answer_in_turn("worktree_list", answers);
    read_the_warning_in_the_other_profile(&mut world);
    read_again(&mut world);
    world.daemon.reply_to(&asked, leaving(THEIRS));
    world.settle();

    assert!(!lists(&world, THEIRS));
    assert!(lists(&world, LOGIN));
}

fn cleanup_on_an_outpost() -> World {
    let mut state = one_desktop(vec![session("s1", "idle")]);
    state.outposts = Some(vec![super::file_links::outpost()]);
    let (world, _) = start_on(state, vec![cleanup_of("box")]);
    world.daemon.on("worktree_list", |_| {
        let unfinished = SavedWorktree {
            path: SEARCH.into(),
            main_repo: "/projects/attn".into(),
            phase: attn_protocol::SavedWorktreePhase::Saving,
            recovery: Some(WorktreeRecovery {
                actions: vec![attn_protocol::WorktreeRecoveryAction::FinishRemoval],
                ..WorktreeRecovery::default()
            }),
            ..SavedWorktree::default()
        };
        let result = WorktreeListResult {
            worktrees: vec![worktree(LOGIN, false)],
            saved: Some(vec![unfinished]),
            ..WorktreeListResult::default()
        };
        worktrees_listed(result)
    });
    world.daemon.on("worktree_keep", |_| ());
    world.daemon.on("delete_worktree", |_| ());
    world
}

fn show_the_outposts_worktrees(world: &mut World) {
    open(world);
    expand(world, CLEANUP);
    click(world, &in_warning(&format!("leaving.{LOGIN}")));
    assert!(has(world, "ledger.machine"));
}

#[test]
fn keys_in_an_outposts_list_never_finish_a_removal_on_the_home() {
    let mut world = cleanup_on_an_outpost();
    show_the_outposts_worktrees(&mut world);
    for key in [Key::Down, Key::Enter] {
        world.gesture(|app| {
            app.key(KeyEvent {
                key,
                mods: Mods::default(),
            })
        });
    }
    assert_eq!(
        world.daemon.sent_of("delete_worktree"),
        Vec::<Request>::new()
    );
    let kept = world.daemon.sent_of("worktree_keep");
    assert_eq!(kept.len(), 1);
    assert_eq!(
        (&kept[0]["path"], &kept[0]["machine"]),
        (&LOGIN.into(), &"box".into())
    );

    let unfinished = format!("saved:{SEARCH}");
    assert_eq!(super::ledger::rows(&world), [LOGIN]);
    assert_eq!(
        name(&world, "ledger.counts"),
        "1 worktree  ·  1 about to be deleted"
    );

    click(&mut world, "ledger.machine");
    assert_eq!(super::ledger::rows(&world), [LOGIN, unfinished.as_str()]);
    assert_eq!(
        name(&world, &format!("ledger.row.{unfinished}.verb")),
        "Finish removal"
    );
}

#[test]
fn what_the_home_says_of_its_worktree_never_shows_on_an_outposts_at_the_same_path() {
    let mut world = cleanup_on_an_outpost();
    super::ledger::open(&mut world);
    click(&mut world, "ledger.tab.worktrees");
    click(&mut world, "ledger.inspector.action.1");
    let asked = world.daemon.sent_of("delete_worktree").pop().unwrap();
    escape(&mut world);

    show_the_outposts_worktrees(&mut world);
    world.daemon.reply_to(
        &asked,
        DeleteWorktreeResultMessage {
            path: LOGIN.into(),
            success: false,
            error: Some("api works here".into()),
            reason_kind: Some("in_use".into()),
            ..DeleteWorktreeResultMessage::new()
        },
    );
    world.settle();

    assert!(!has(&world, &format!("ledger.row.{LOGIN}.note")));
}
