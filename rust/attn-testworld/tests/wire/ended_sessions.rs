use attn_protocol::{CrewStartResult, SessionPlacement, SpawnSessionMessage};
use attn_testworld::{App, CLAUDE, World, git_repository};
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
    w.launched(&started.session_id).exit(0);
    w.await_crash();

    w.start();
    w.app();
    w.settle();
    assert_closed(&w, &started.session_id);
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

fn spawn_shell(w: &World, app: &App) -> String {
    let spawn = SpawnSessionMessage {
        id: Uuid::new_v4().to_string(),
        agent: SHELL.into(),
        cwd: git_repository(w, "shop").to_str().unwrap().into(),
        profile_id: app.selected_profile(),
        placement: Some(SessionPlacement::default()),
        cols: 100,
        rows: 30,
        ..SpawnSessionMessage::new()
    };
    app.send(&spawn);
    spawn.id
}

fn assert_closed(w: &World, session: &str) {
    let open = w.client().query();
    assert!(
        open.iter().all(|listed| listed.id != session),
        "the session whose program ended is still open"
    );
}
