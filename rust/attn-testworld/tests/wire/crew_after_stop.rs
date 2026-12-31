#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::path::Path;

use attn_testworld::{CLAUDE, Client, World};
use serde_json::{Value, json};

const PULL_REQUEST: &str = "https://github.test/acme/shop/pull/71";
const CHARTER: &str = "What I care about.";

#[test]
fn a_create_stopped_between_the_name_and_the_record_leaves_the_name_free() {
    let mut w = World::new(&[CLAUDE]);
    w.restart_crashing_at("crew-member-identified");
    w.client().run_into_crash("crew create", keel());
    w.await_crash();

    w.start();
    let created: Value = w.client().run("crew create", keel());
    assert_eq!(created["name"], "Keel");
    assert_eq!(member(&w.client(), "Keel")["id"], created["id"]);
}

#[test]
fn a_retirement_stopped_as_it_is_saved_is_finished_by_the_next_start() {
    a_retirement_stopped_at("crew-member-retired");
}

#[test]
fn a_retirement_stopped_while_it_releases_a_seed_is_finished_by_the_next_start() {
    a_retirement_stopped_at("crew-claim-releasing");
}

#[test]
fn a_retirement_stopped_once_the_close_is_asked_for_asks_only_once() {
    a_retirement_stopped_at("crew-close-requested");
}

#[test]
fn a_home_stopped_on_its_way_to_another_notebook_ends_where_its_record_says() {
    let mut w = World::new(&[CLAUDE]);
    let home = keel_with_a_charter(&mut w);
    let notebook = w.path("another-notebook");
    w.app().set("notebook.root", notebook.to_str().unwrap());
    w.restart_crashing_at("crew-home-moved");
    w.client()
        .run_into_crash("crew move-home", json!({"member": "Keel"}));
    w.await_crash();

    w.start();
    w.settle();
    let moved = home_with_the_charter(&w, "Keel");
    assert!(!Path::new(&home).exists(), "a home stayed at {home}");
    assert!(moved.starts_with(notebook.to_str().unwrap()), "{moved}");
}

#[test]
fn a_rename_stopped_while_the_home_moves_ends_with_the_name_and_the_home_together() {
    let mut w = World::new(&[CLAUDE]);
    let home = keel_with_a_charter(&mut w);
    w.restart_crashing_at("crew-home-moved");
    w.client()
        .run_into_crash("crew rename", json!({"member": "Keel", "name": "Fern"}));
    w.await_crash();

    w.start();
    w.settle();
    let moved = home_with_the_charter(&w, "Fern");
    assert!(!Path::new(&home).exists(), "a home stayed at {home}");
    assert!(moved.ends_with("/fern"), "{moved}");
}

fn a_retirement_stopped_at(point: &str) {
    let mut w = World::new(&[CLAUDE]);
    let cli = w.client();
    let _: Value = cli.run("crew create", keel());
    let started: Value = cli.run("crew start", json!({"member": "Keel"}));
    let session: String = started["session_id"].as_str().unwrap().into();
    w.launched(&session).prompted();
    let planted: Value = cli.run_as(&session, "seed plant", json!({"title": "Add a discount"}));
    let seed = &planted["id"];
    let _: Value = cli.run_as(&session, "seed tend", json!({"seed": seed}));
    let _: Value = cli.run_as(&session, "pr record", json!({"url": PULL_REQUEST}));
    let watch = json!({"url": PULL_REQUEST, "mode": "green"});
    let _: Value = cli.run_as(&session, "pr watch", watch);
    w.restart_crashing_at(point);
    w.client()
        .run_into_crash("crew retire", json!({"member": "Keel"}));
    w.await_crash();

    w.start();
    w.settle();
    let cli = w.client();
    let shown: Value = cli.run("seed show", json!({"seed": seed}));
    assert_eq!(shown["seed"]["status"], "planted", "{shown}");
    let log: Value = cli.run("seed notes", json!({"seed": seed}));
    let told = log.to_string().matches("was retired").count();
    assert_eq!(told, 1, "notes of the release: {log}");
    let watched: Value = cli.run_as(&session, "pr status", json!({}));
    assert!(!watched.to_string().contains(PULL_REQUEST), "{watched}");
    let inbox: Value = cli.run_as(&session, "agent inbox", json!({}));
    let asked = inbox["items"].to_string();
    let asked = asked.matches("asking you to close this session").count();
    assert_eq!(asked, 1, "requests to close: {inbox}");
    let _: Value = cli.run_as(&session, "handoff", json!({"letter": "All is settled."}));
    w.settle();
    let open = cli.query();
    assert!(
        open.iter().all(|open| open.id.as_str() != session),
        "{open:?}"
    );
}

fn keel() -> Value {
    json!({"name": "Keel", "agent": CLAUDE})
}

fn keel_with_a_charter(w: &mut World) -> String {
    let created: Value = w.client().run("crew create", keel());
    let home: String = created["home_dir"].as_str().unwrap().into();
    fs::write(Path::new(&home).join("CHARTER.md"), CHARTER).unwrap();
    home
}

fn member(cli: &Client, name: &str) -> Value {
    let roster: Value = cli.run("crew list", json!({}));
    let mut members = roster["members"].as_array().unwrap().iter();
    let found = members.find(|member| member["name"] == name);
    found
        .unwrap_or_else(|| panic!("no {name} in {roster}"))
        .clone()
}

fn home_with_the_charter(w: &World, name: &str) -> String {
    let listed = member(&w.client(), name);
    let home: String = listed["home_dir"].as_str().unwrap().into();
    let charter = fs::read_to_string(Path::new(&home).join("CHARTER.md"));
    assert_eq!(charter.unwrap_or_default(), CHARTER, "{listed}");
    home
}
