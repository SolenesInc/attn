use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_protocol::{DelegateResult, DelegateResultMessage, SeedContinuation};
use attn_testkit::{Request, Target, World};
use serde_json::json;

use super::*;

const SEED: &str = "Parser rewrite";

fn continued(continuation: SeedContinuation) -> Seed {
    with(seed("s-hand11", SEED), |s| {
        s.continuation = Some(continuation)
    })
}

fn placed() -> SeedContinuation {
    SeedContinuation {
        agent: "claude".into(),
        cwd: "/tmp/placed".into(),
        repository_root: Some("/tmp".into()),
        branch: Some("feature".into()),
        handover_placement: "reuse_cwd".into(),
        directory_state: "present".into(),
        ..SeedContinuation::default()
    }
}

fn handed_over(request: &Request) -> Value {
    message(DelegateResultMessage {
        request_id: request["request_id"].as_str().map(str::to_owned),
        success: true,
        result: Some(DelegateResult {
            session_id: attn_protocol::SessionID::new("tender"),
            ..DelegateResult::default()
        }),
        ..DelegateResultMessage::new()
    })
}

fn opened(
    seeds: Vec<Seed>,
    delegate: impl Fn(&Request) -> Option<Value> + Send + Sync + 'static,
) -> World {
    let daemon = daemon(seeds, Vec::new());
    daemon.on("delegate", delegate);
    let mut world = open_garden_with(daemon);
    open_row(&mut world, SEED);
    world
}

fn value(world: &World, part: &str) -> Option<String> {
    world
        .screen()
        .get(Target::key(format!("garden.handover.{part}")))
        .value
}

fn write(world: &mut World, part: &str, words: &str) {
    press(world, &format!("garden.handover.{part}"));
    world.gesture(|app| app.type_text(words));
}

fn press(world: &mut World, key: &str) {
    bring_into_view(world, &Target::key(key));
    world.gesture(|app| app.click(Target::key(key)));
}

fn checkout(world: &World) -> Option<String> {
    world
        .screen()
        .descendants(Target::key("garden.handover.checkout"))
        .into_iter()
        .filter(|n| n.role == "radio-button")
        .find(|n| n.is("checked"))
        .and_then(|n| n.name)
}

fn cmd_enter(world: &mut World) {
    key_with(
        world,
        Key::Enter,
        Mods {
            cmd: true,
            ..Mods::default()
        },
    );
}

#[test]
fn hands_a_seed_over_to_a_new_agent_with_the_users_note_and_goes_to_it() {
    let mut world = opened(vec![continued(placed())], |r| Some(handed_over(r)));

    click(&mut world, "Handover");
    assert_eq!(
        focused(&world).and_then(|n| n.key).as_deref(),
        Some("garden.handover.field")
    );
    world.gesture(|app| app.type_text("Continue from the parser tests."));
    cmd_enter(&mut world);

    let sent = world.daemon.sent_of("delegate");
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0]["assignment"],
        json!({"kind": "seed", "seed_id": "s-hand11", "handover": {"note": "Continue from the parser tests."}})
    );
    assert_eq!(
        (&sent[0]["cwd"], &sent[0]["checkout"], &sent[0]["agent"]),
        (
            &json!("/tmp/placed"),
            &json!({"kind": "reuse", "branch": "feature"}),
            &json!("claude")
        )
    );
    assert_eq!(
        world.daemon.sent_of("desktop_show_session").last().unwrap()["session_id"],
        "tender"
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.handover.form"))
            .is_none()
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn places_a_handover_where_the_user_says_when_the_saved_folder_cannot_be_reused() {
    let mut world = opened(
        vec![continued(SeedContinuation {
            handover_placement: "placement_required".into(),
            placement_reason: Some("the old directory is unavailable".into()),
            branch: None,
            ..placed()
        })],
        |r| Some(handed_over(r)),
    );

    click(&mut world, "Handover");
    assert_eq!(value(&world, "cwd").as_deref(), Some(""));
    assert_eq!(checkout(&world).as_deref(), Some("Not a Git folder"));
    write(&mut world, "cwd", "/tmp/new-home");
    world.gesture(|app| {
        app.click(Target::role("radio-button").name("Create a new branch worktree"))
    });
    write(&mut world, "branch", "feature/new-home");
    key(&mut world, Key::Enter);
    assert_eq!(
        world
            .screen()
            .find(Target::key("garden.handover.error"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("Start from is required.")
    );
    assert!(world.daemon.sent_of("delegate").is_empty());
    press(&mut world, "garden.handover.share");
    write(&mut world, "from", "origin/next");
    key(&mut world, Key::Enter);

    let sent = world.daemon.sent_of("delegate");
    assert_eq!(
        sent[0]["assignment"],
        json!({"kind": "seed", "seed_id": "s-hand11", "handover": {}})
    );
    assert_eq!(
        (
            &sent[0]["cwd"],
            &sent[0]["checkout"],
            &sent[0]["allow_worktree_reuse"],
            &sent[0]["agent"]
        ),
        (
            &json!("/tmp/new-home"),
            &json!({"kind": "new_worktree", "branch": "feature/new-home", "from": "origin/next"}),
            &json!(true),
            &json!("claude")
        )
    );
    world.advance(Duration::from_millis(400));
    assert!(world.comes_to_rest());
}

#[test]
fn recreates_a_missing_branch_checkout_from_its_repository_context() {
    let mut world = opened(
        vec![continued(SeedContinuation {
            cwd: "/tmp/missing-worktree/subdir".into(),
            directory_state: "missing".into(),
            handover_placement: "recreate_branch".into(),
            repository_root: Some("/tmp/repo".into()),
            repository_subdir: Some("subdir".into()),
            branch: Some("feature/recreate".into()),
            ..placed()
        })],
        |_| None,
    );

    click(&mut world, "Handover");

    assert_eq!(value(&world, "cwd").as_deref(), Some("/tmp/repo/subdir"));
    assert_eq!(
        checkout(&world).as_deref(),
        Some("Create a worktree for an existing branch")
    );
    assert_eq!(value(&world, "branch").as_deref(), Some("feature/recreate"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn retries_an_unanswered_handover_under_the_same_request_and_a_refused_one_under_a_new_one() {
    let calls = Arc::new(Mutex::new(0));
    let counted = calls.clone();
    let mut world = opened(vec![continued(placed())], move |r| {
        let mut calls = counted.lock().unwrap();
        *calls += 1;
        (*calls == 2).then(|| {
            message(DelegateResultMessage {
                request_id: r["request_id"].as_str().map(str::to_owned),
                success: false,
                error: Some("the folder is in use".into()),
                ..DelegateResultMessage::new()
            })
        })
    });
    let failure = |world: &World| {
        world
            .screen()
            .find(Target::key("garden.handover.error"))
            .and_then(|n| n.name)
    };

    click(&mut world, "Handover");
    cmd_enter(&mut world);
    world.daemon.disconnect();
    world.settle();
    world.advance(std::time::Duration::from_secs(1));
    assert_eq!(
        failure(&world).as_deref(),
        Some("the daemon did not answer")
    );
    press(&mut world, "garden.handover.send");
    assert_eq!(failure(&world).as_deref(), Some("the folder is in use"));
    press(&mut world, "garden.handover.send");

    let sent = world.daemon.sent_of("delegate");
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[1]["request_id"], sent[0]["request_id"]);
    assert_ne!(sent[2]["request_id"], sent[1]["request_id"]);
}

#[test]
fn waits_for_the_seeds_current_revision_before_offering_handover() {
    let holding = Arc::new(Mutex::new(false));
    let held = holding.clone();
    let daemon = daemon(Vec::new(), Vec::new());
    let current = Arc::new(Mutex::new(continued(placed())));
    let read = current.clone();
    daemon.on("seed_document_get", move |r: &Request| {
        (!*held.lock().unwrap()).then(|| document_reply(r, Some(read.lock().unwrap().clone())))
    });
    let mut world = open_garden_with(daemon.state(initial(vec![continued(placed())], Vec::new())));
    open_row(&mut world, SEED);
    assert!(
        world
            .screen()
            .find(Target::role("button").name("Handover"))
            .is_some()
    );

    *holding.lock().unwrap() = true;
    let newer = with(continued(placed()), |s| s.rev = 2);
    *current.lock().unwrap() = newer.clone();
    push(&mut world, vec![newer]);

    assert!(
        world
            .screen()
            .find(Target::role("button").name("Handover"))
            .is_none()
    );
}

#[test]
fn a_handover_with_no_harness_to_suggest_names_none_and_starts_nothing_until_one_is_chosen() {
    let unnamed = SeedContinuation {
        agent: String::new(),
        ..placed()
    };
    let mut world = opened(vec![continued(unnamed)], |r| Some(handed_over(r)));
    let harness = |id: &str, name: &str, offered: bool| attn_protocol::Harness {
        id: id.into(),
        name: name.into(),
        terminal: Some(attn_protocol::HarnessAdapter {
            offered,
            installation: attn_protocol::HarnessInstallation::Installed,
            ..attn_protocol::HarnessAdapter::default()
        }),
        ..attn_protocol::Harness::default()
    };
    world.daemon.emit(attn_protocol::HarnessCatalogMessage {
        harnesses: vec![
            harness("claude", "Claude Code", true),
            harness("codex", "Codex", true),
            harness("opencode", "OpenCode", false),
        ],
        ..attn_protocol::HarnessCatalogMessage::new()
    });
    world.settle();

    click(&mut world, "Handover");
    let choices = |world: &World| -> Vec<(String, bool)> {
        world
            .screen()
            .descendants(Target::key("garden.handover.agent"))
            .into_iter()
            .filter(|n| n.role == "radio-button")
            .map(|n| (n.name.clone().unwrap_or_default(), n.is("checked")))
            .collect()
    };
    assert_eq!(
        choices(&world),
        [("Claude Code".into(), false), ("Codex".into(), false)]
    );
    cmd_enter(&mut world);
    assert!(world.daemon.sent_of("delegate").is_empty());
    assert!(
        world
            .screen()
            .find(Target::key("garden.handover.error"))
            .and_then(|n| n.name)
            .is_some_and(|said| said.contains("Harness is required."))
    );

    press(&mut world, "garden.handover.agent.codex");
    assert_eq!(
        choices(&world),
        [("Claude Code".into(), false), ("Codex".into(), true)]
    );
    press(&mut world, "garden.handover.send");
    let sent = world.daemon.sent_of("delegate");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["agent"], "codex");
}

#[test]
fn a_handover_to_a_harness_that_runs_only_in_chats_starts_a_chat() {
    let unnamed = SeedContinuation {
        agent: String::new(),
        ..placed()
    };
    let mut world = opened(vec![continued(unnamed)], |r| Some(handed_over(r)));
    let adapter = attn_protocol::HarnessAdapter {
        offered: true,
        installation: attn_protocol::HarnessInstallation::Installed,
        ..attn_protocol::HarnessAdapter::default()
    };
    world.daemon.emit(attn_protocol::HarnessCatalogMessage {
        harnesses: vec![
            attn_protocol::Harness {
                id: "claude".into(),
                name: "Claude Code".into(),
                terminal: Some(adapter.clone()),
                chat: Some(adapter.clone()),
                ..attn_protocol::Harness::default()
            },
            attn_protocol::Harness {
                id: "opencode".into(),
                name: "OpenCode".into(),
                chat: Some(adapter),
                ..attn_protocol::Harness::default()
            },
        ],
        ..attn_protocol::HarnessCatalogMessage::new()
    });
    world.settle();

    click(&mut world, "Handover");
    press(&mut world, "garden.handover.agent.opencode");
    press(&mut world, "garden.handover.send");

    let sent = world.daemon.sent_of("delegate");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["agent"], "opencode");
    assert_eq!(sent[0]["kind"], "chat");
}
