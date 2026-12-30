#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;

use attn_testworld::{CLAUDE, World};
use serde_json::{Value, json};

const REPORTED: &str = "automation-outcome-recorded";

#[test]
fn a_failed_run_stopped_after_its_report_is_not_delivered_by_the_next_start() {
    let mut w = World::new(&[CLAUDE]);
    let folder = w.path("gone");
    fs::create_dir_all(&folder).unwrap();
    let definition = format!(
        "api_version: attn.dev/automations/v1alpha1
name: Vanished
trigger: {{type: manual}}
prompt: Check the folder.
launch: {{driver: claude}}
location: {{type: directory, path: {folder:?}}}
"
    );
    let id = applied(&w, &definition);
    fs::remove_dir(&folder).unwrap();
    w.restart_crashing_at(REPORTED);
    let run = json!({"id": id, "request_id": "first", "wait": true});
    w.client().run_into_crash("automation run", run);
    w.await_crash();
    fs::create_dir_all(&folder).unwrap();

    w.start();
    w.settle();
    let run = only_run(&w, &id);
    assert_eq!(run["state"], "failed", "{run}");
    assert_reported_once(&w, &run, "Automation delivery failed");
}

#[test]
fn a_cancelled_run_stopped_after_its_report_stays_cancelled() {
    let mut w = World::new(&[CLAUDE]);
    let definition = "api_version: attn.dev/automations/v1alpha1
name: Review by hand
trigger: {type: manual}
prompt: Review this pull request.
launch: {driver: claude, model: claude-sonnet-fake}
location:
  type: repository_worktree
  repository_sources:
    default: {type: managed_cache}
";
    let id = applied(&w, definition);
    let review = json!({
        "provider": "github", "host": "github.test", "owner": "acme", "repository": "shop",
        "number": 42, "url": "https://github.test/acme/shop/pull/42", "state": "open",
        "draft": false, "head_sha": "a".repeat(40),
    });
    let run = json!({"id": id, "request_id": "review-42", "input": review, "wait": true});
    let held = w.client().refusal("automation run", run).message;
    assert!(held.contains("not authenticated"), "{held}");
    w.restart_crashing_at(REPORTED);
    w.client()
        .run_into_crash("automation disable", json!({"id": id}));
    w.await_crash();

    w.start();
    w.settle();
    let run = only_run(&w, &id);
    assert_eq!(run["state"], "cancelled", "{run}");
    assert_reported_once(&w, &run, "disabled before delivery");
}

fn applied(w: &World, definition: &str) -> Value {
    let applied: Value = w
        .client()
        .run("automation apply", json!({"definition": definition}));
    applied["id"].clone()
}

fn only_run(w: &World, id: &Value) -> Value {
    let listed: Value = w.client().run("automation runs", json!({"id": id}));
    let runs = listed["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 1, "{listed}");
    runs[0].clone()
}

fn assert_reported_once(w: &World, run: &Value, words: &str) {
    let cli = w.client();
    let seed = json!({"seed": run["seed_id"]});
    let shown: Value = cli.run("seed show", seed.clone());
    assert_eq!(shown["seed"]["status"], "withered", "{shown}");
    let log: Value = cli.run("seed notes", seed);
    let told = log["notes"].as_array().unwrap().iter();
    let told = told.filter(|note| note["body"].as_str().unwrap().contains(words));
    assert_eq!(told.count(), 1, "{log}");
}
