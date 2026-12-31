#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::path::{Path, PathBuf};

use attn_protocol::{
    LaunchWorktree, ProfileID, SessionPlacement, SpawnSessionMessage, UnregisterMessage,
};
use attn_testworld::{App, CLAUDE, World, branches, git_repository};
use uuid::Uuid;

#[test]
fn a_launch_dropped_before_its_worktree_goes_leaves_none_after_the_next_start() {
    a_drop_stopped_at("launch-dropped");
}

#[test]
fn a_launch_dropped_before_its_branch_goes_leaves_none_after_the_next_start() {
    a_drop_stopped_at("dropped-launch-folder-gone");
}

fn a_drop_stopped_at(point: &str) {
    let mut w = World::new(&[CLAUDE]);
    w.app();
    let repo = git_repository(&w, "shop");
    w.restart_crashing_at(point);
    let app = w.app();
    let worktree = close_while_the_agent_starts(&w, &app, &repo);
    w.await_crash();

    w.start();
    w.app();
    w.settle();
    assert!(!worktree.exists(), "the worktree of the dropped launch");
    assert_eq!(branches(&repo), ["main"]);
}

fn close_while_the_agent_starts(w: &World, app: &App, repo: &Path) -> PathBuf {
    let worktree = repo.with_file_name("shop--discount");
    let steps = w.pause_every("launch-step-running");
    let closing = w.pause_at("launch-close-waiting");
    let spawn = SpawnSessionMessage {
        id: attn_protocol::SessionID::new(Uuid::new_v4().to_string()),
        agent: CLAUDE.into(),
        cwd: repo.to_str().unwrap().into(),
        profile_id: ProfileID::new(app.selected_profile()),
        placement: Some(SessionPlacement::default()),
        cols: 100,
        rows: 30,
        worktree: Some(LaunchWorktree {
            branch: "discount".into(),
            ..LaunchWorktree::default()
        }),
        ..SpawnSessionMessage::new()
    };
    app.send(&spawn);
    let mut step = steps.held();
    while !worktree.exists() {
        step.release();
        step = steps.held();
    }
    app.send(&UnregisterMessage {
        id: spawn.id,
        ..UnregisterMessage::new()
    });
    closing.held().release();
    step.release();
    worktree
}
