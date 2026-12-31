#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use attn_protocol::{DelegateAssignment, DelegateCheckout, DelegateMessage, DelegateResultMessage};
use attn_testworld::{App, CLAUDE, Client, World, git, git_repository};
use serde_json::{Value, json};

const BRIEF: &str = "Add a discount field";

#[test]
fn a_failed_delegation_stopped_before_it_is_reported_is_reported_and_not_started_again() {
    a_failed_delegation_stopped_at("delegation-failed");
}

#[test]
fn a_failed_delegation_stopped_while_it_is_reported_is_reported_and_not_started_again() {
    a_failed_delegation_stopped_at("delegation-claim-restored");
}

#[test]
fn a_request_sent_again_hears_that_the_delegation_failed_once_its_seed_tells_of_it() {
    let mut w = World::new(&[CLAUDE]);
    let gone = w.path("gone");
    fs::create_dir_all(&gone).unwrap();
    let request = DelegateMessage {
        checkout: None,
        ..delegation(&gone)
    };
    let failing = w.pause_at("delegation-spawning");
    let telling = w.pause_at("delegation-claim-restored");
    w.app().send(&request);
    let spawning = failing.held();
    fs::remove_dir_all(&gone).unwrap();
    spawning.release();
    let telling = telling.held();

    let awaited = w.pause_at("delegation-telling-awaited");
    let client = w.client();
    let asked = thread::spawn(move || {
        let failure = client.delegation_failure(&request);
        (failure, log_of(&client, &planted(&client)))
    });
    awaited.held().release();
    telling.release();
    let (failure, told) = asked.join().unwrap();
    assert!(told.contains(&failure), "{failure:?} not reported: {told}");
}

#[test]
fn an_app_resending_a_failed_delegation_hears_the_failure_once_its_seed_tells_of_it() {
    let mut w = World::new(&[CLAUDE]);
    let gone = w.path("gone");
    fs::create_dir_all(&gone).unwrap();
    let request = DelegateMessage {
        checkout: None,
        ..delegation(&gone)
    };
    let failing = w.pause_at("delegation-spawning");
    let telling = w.pause_at("delegation-claim-restored");
    let first = w.app();
    first.send(&request);
    let spawning = failing.held();
    fs::remove_dir_all(&gone).unwrap();
    spawning.release();
    let telling = telling.held();

    let awaited = w.pause_at("delegation-telling-awaited");
    let second = w.app();
    second.send(&request);
    awaited.held().release();
    telling.release();
    let reply: DelegateResultMessage = second
        .await_event("delegate_result", |m: &DelegateResultMessage| {
            m.request_id.as_deref() == Some("discount")
        });
    assert!(!reply.success, "{reply:?}");
    let failure = reply.error.unwrap_or_default();
    let told = log_of(&w.client(), &planted(&w.client()));
    assert!(told.contains(&failure), "{failure:?} not reported: {told}");
}

#[test]
fn a_delegation_stopped_once_its_worktree_is_made_goes_on_in_that_worktree() {
    let mut w = World::new(&[CLAUDE]);
    let (repo, worktree) = shop(&w);
    fs::write(repo.join("price.txt"), "10").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "price"]);
    w.restart_crashing_at("delegation-worktree-made");
    w.app().send(&delegation(&repo));
    w.await_crash();
    let price = worktree.join("price.txt");
    fs::remove_file(&price).expect("the stop came before the worktree");

    w.start();
    let app = w.app();
    let answer = delegate(&app, &repo);
    assert!(answer.success, "{:?}", answer.error);
    let sessions = w.client().query();
    let folders: Vec<&str> = sessions
        .iter()
        .map(|s| s.directory.as_unverified_str())
        .collect();
    assert_eq!(folders, [worktree.to_str().unwrap()]);
    assert_eq!(fs::read_to_string(&price).unwrap(), "10");
    let listed = git(&repo, &["worktree", "list", "--porcelain"]);
    assert!(!listed.contains("locked"), "still locked: {listed}");
}

fn a_failed_delegation_stopped_at(point: &str) {
    let mut w = World::new(&[CLAUDE]);
    let (repo, worktree) = shop(&w);
    w.restart_crashing_at("delegation-seed-tended");
    w.app().send(&delegation(&repo));
    w.await_crash();
    fs::remove_dir_all(&worktree).unwrap();
    fs::write(&worktree, "in the way").unwrap();
    w.start_into_crash(point);
    fs::remove_file(&worktree).unwrap();

    w.start();
    let app = w.app();
    w.settle();
    let answer = delegate(&app, &repo);
    let error = answer.error.unwrap_or_default();
    assert!(
        error.contains("is not a directory"),
        "it ended with {error:?}"
    );
    assert!(w.client().query().is_empty(), "an agent runs");
    let seed = planted(&w.client());
    assert!(seed["tender"].is_null(), "the failed agent tends {seed}");
    let told = log_of(&w.client(), &seed);
    assert!(told.contains("is not a directory"), "not reported: {told}");
}

fn planted(client: &Client) -> Value {
    let seeds: Value = client.run("seed ls", json!({}));
    let seeds = seeds["seeds"].as_array().unwrap();
    let planted = seeds.iter().find(|seed| seed["title"] == BRIEF);
    planted.expect("the delegation's seed").clone()
}

fn log_of(client: &Client, seed: &Value) -> String {
    let log: Value = client.run("seed notes", json!({"seed": seed["id"]}));
    log["notes"].to_string()
}

fn shop(w: &World) -> (PathBuf, PathBuf) {
    let repo = git_repository(w, "shop");
    (repo, w.path("shop--discount"))
}

fn delegation(repo: &Path) -> DelegateMessage {
    DelegateMessage {
        request_id: "discount".into(),
        cwd: repo.to_str().unwrap().into(),
        agent: Some(CLAUDE.into()),
        assignment: DelegateAssignment {
            kind: attn_protocol::DelegateAssignmentKind::New,
            brief: Some(BRIEF.into()),
            ..DelegateAssignment::default()
        },
        checkout: Some(DelegateCheckout {
            kind: attn_protocol::DelegateCheckoutKind::NewWorktree,
            branch: "discount".into(),
            from: Some("main".into()),
            ..DelegateCheckout::default()
        }),
        ..DelegateMessage::new()
    }
}

fn delegate(app: &App, repo: &Path) -> DelegateResultMessage {
    app.request(&delegation(repo), "delegate_result", |_| true)
}
