use attn_protocol::{
    CrewStartResult, ProfileID, SessionExitedMessage, SessionPlacement, SpawnSessionMessage,
};
use attn_testworld::{App, CLAUDE, World, git_repository, queried_session};
use serde_json::json;
use uuid::Uuid;

const SHELL: &str = "shell";

#[test]
fn a_session_whose_program_ended_normally_is_closed_by_the_next_start() {
    let mut w = World::new(&[CLAUDE]);
    w.restart_crashing_at("session-exit-told");
    let app = w.app();
    let session = w.spawn(&app, SHELL, &w.path("shop"), |_| {});
    app.type_line(&session, "exit 0");
    w.await_crash();

    w.start();
    w.app();
    w.settle();
    assert_closed(&w, &session);
}

#[test]
fn a_crew_members_session_that_ended_normally_is_closed_by_the_next_start() {
    let mut w = World::new(&[CLAUDE]);
    w.restart_crashing_at("session-exit-held");
    w.app();
    let start = json!({"member": "chief", "agent": CLAUDE});
    let started: CrewStartResult = w.client().run("crew start", start);
    w.launched(started.session_id.as_str()).exit(0);
    w.await_crash();

    w.start();
    w.app();
    w.settle();
    assert_closed(&w, started.session_id.as_str());
}

#[test]
fn a_session_whose_program_ends_while_its_launch_finishes_is_closed() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let started = w.pause_at("launch-terminal-started");
    let closing = w.pause_at("launch-close-waiting");
    let session = spawn_shell(&w, &app);
    let started = started.held();
    app.type_line(&session, "exit 0");
    closing.held().release();
    started.release();
    w.settle();
    assert_closed(&w, &session);
}

#[test]
fn a_session_closed_while_its_terminal_exit_is_committing_still_runs_exit_reactions() {
    let mut w = World::new(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    let session = w.spawn(&app, SHELL, &w.path("shop"), |_| {});
    w.settle();
    let state = queried_session(&cli, &session).state;

    let removed = w.pause_at("pty-exit-runtime-removed");
    app.type_line(&session, "exit 1");
    let removed = removed.held();

    let saving = w.pause_at(&format!("monitor-runtime-saving:{state}"));
    removed.release();
    let saving = saving.held();

    let forgetting = w.pause_at("session-close-forgetting-monitor");
    let closer = w.client();
    let close_session = session.clone();
    #[expect(
        clippy::disallowed_methods,
        reason = "test runs unregister concurrently while exit commit is paused"
    )]
    let closing = std::thread::spawn(move || closer.unregister(&close_session));
    forgetting.held().release();
    assert_closed(&w, &session);

    saving.release();
    closing.join().unwrap();
    w.settle();
    let exited: Vec<SessionExitedMessage> = app.take_events("session_exited");
    assert!(
        exited
            .iter()
            .any(|event| event.session_id.as_str() == session && event.exit_code == 1),
        "expected session_exited for closed session whose exit commit raced close, got {exited:?}"
    );
}

fn spawn_shell(w: &World, app: &App) -> String {
    let spawn = SpawnSessionMessage {
        id: attn_protocol::SessionID::new(Uuid::new_v4().to_string()),
        agent: SHELL.into(),
        cwd: git_repository(w, "shop").to_str().unwrap().into(),
        profile_id: ProfileID::new(app.selected_profile()),
        placement: Some(SessionPlacement::default()),
        cols: 100,
        rows: 30,
        ..SpawnSessionMessage::new()
    };
    app.send(&spawn);
    spawn.id.into_inner()
}

fn assert_closed(w: &World, session: &str) {
    let open = w.client().query();
    assert!(
        open.iter().all(|listed| listed.id.as_str() != session),
        "the session whose program ended is still open"
    );
}
