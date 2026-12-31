use attn_protocol::{
    CreateWorktreeMessage, CreateWorktreeResultMessage, DeleteWorktreeMessage,
    DeleteWorktreeResultMessage,
};
use attn_testworld::{App, CLAUDE, World, git_repository};
use serde_json::{Value, json};

struct Removed {
    path: String,
    session: String,
    seed: String,
}

#[test]
fn a_removal_stopped_before_it_is_saved_is_finished_by_the_next_start() {
    a_removal_stopped_at("saved-checkout-removed");
}

#[test]
fn a_removal_stopped_as_it_is_saved_is_finished_by_the_next_start() {
    a_removal_stopped_at("facts-waiting");
}

#[test]
fn a_removal_stopped_once_it_is_told_is_finished_by_the_next_start() {
    a_removal_stopped_at("facts-carried");
}

#[test]
fn a_removal_stopped_before_its_job_is_queued_is_finished_by_the_next_start() {
    a_removal_stopped_at("jobs-waiting");
}

#[test]
fn a_removal_stopped_as_its_job_is_queued_is_finished_by_the_next_start() {
    a_removal_stopped_at("jobs-carried");
}

#[test]
fn a_removal_stopped_while_its_job_runs_is_finished_by_the_next_start() {
    a_removal_stopped_at("worktree-sessions-closed");
}

#[test]
fn a_delete_answers_once_the_sessions_are_closed_and_the_seeds_have_their_note() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let removed = worktree_with_a_session(&w, &app);
    let answer = delete(&app, &removed.path);
    assert!(answer.success, "{:?}", answer.error);
    assert_followed(&w, &removed);
}

#[test]
fn a_delete_refused_for_a_running_session_prints_the_command_that_deletes_it_in_the_named_profile()
{
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let removed = worktree_with_a_session(&w, &app);
    let named = ["--profile", "default"];
    let refused = w.attn(
        &[&["worktree", "delete"][..], &named, &[&removed.path]].concat(),
        "",
    );
    assert!(!refused.accepted, "{refused:?}");
    let (_, printed) = refused
        .stderr
        .split_once("to close them and delete it: attn ")
        .unwrap_or_else(|| panic!("{refused:?}"));
    let printed = printed.lines().next().unwrap().replace('"', "");
    assert!(printed.contains("--profile default"), "{refused:?}");
    let deleted = w.attn(&printed.split(' ').collect::<Vec<_>>(), "");
    assert!(deleted.accepted, "attn {printed}: {deleted:?}");
    assert_followed(&w, &removed);
}

fn a_removal_stopped_at(point: &str) {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let removed = worktree_with_a_session(&w, &app);
    w.restart_crashing_at(point);
    let app = w.app();
    app.send(&deletion(&removed.path));
    w.await_crash();

    w.start();
    let app = w.app();
    w.settle();
    assert_followed(&w, &removed);
    let again = delete(&app, &removed.path);
    assert!(again.success, "a second delete: {:?}", again.error);
}

fn worktree_with_a_session(w: &World, app: &App) -> Removed {
    let repo = git_repository(w, "shop");
    let made: CreateWorktreeResultMessage = app.request(
        &CreateWorktreeMessage {
            main_repo: repo.to_str().unwrap().into(),
            branch: "discount".into(),
            ..CreateWorktreeMessage::new()
        },
        "create_worktree_result",
        |_| true,
    );
    let path = made.path.unwrap_or_else(|| panic!("{:?}", made.error));
    let session = w.spawn(app, CLAUDE, path.as_ref(), |_| {});
    w.launched(&session);
    let cli = w.client();
    let planted = json!({"title": "Add a discount field"});
    let planted: Value = cli.run_as(&session, "seed plant", planted);
    let seed: String = planted["id"].as_str().unwrap().into();
    let _: Value = cli.run_as(&session, "seed tend", json!({"seed": seed}));
    Removed {
        path,
        session,
        seed,
    }
}

fn deletion(path: &str) -> DeleteWorktreeMessage {
    DeleteWorktreeMessage {
        path: path.into(),
        close_sessions: Some(true),
        ..DeleteWorktreeMessage::new()
    }
}

fn delete(app: &App, path: &str) -> DeleteWorktreeResultMessage {
    app.request(&deletion(path), "delete_worktree_result", |_| true)
}

fn assert_followed(w: &World, removed: &Removed) {
    let cli = w.client();
    let open = cli.query();
    assert!(
        open.iter()
            .all(|session| session.id.as_str() != removed.session),
        "the session of the removed worktree is still open"
    );
    let log: Value = cli.run("seed notes", json!({"seed": removed.seed}));
    let told = format!("deleted the worktree {}", removed.path);
    assert!(
        log["notes"].to_string().contains(&told),
        "no note of the removal on the seed: {log}"
    );
}
