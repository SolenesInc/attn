use std::time::Duration;

use attn_app::Action;
use attn_protocol::{
    AuthorState, AuthorsUpdatedMessage, FetchPRDetailsResultMessage, InitialStateMessage, PR,
    PRActionResultMessage, PRsUpdatedMessage, RepoState, ReposUpdatedMessage, SpawnResultMessage,
};
use attn_testkit::{Target, World, message};
use rune::{Key, KeyEvent, Mods};

use super::queue::one_desktop;
use super::sidebar::chord;

const MERGE: &str = "home.prs.merge-dialog";

fn pr(id: &str, number: i64, role: &str, title: &str) -> PR {
    PR {
        id: id.into(),
        number,
        role: role.into(),
        title: title.into(),
        repo: "victorarias/attn".into(),
        author: if role == "author" { "me" } else { "someone" }.into(),
        reason: if role == "author" {
            "ready_to_merge"
        } else {
            "review_requested"
        }
        .into(),
        url: format!("https://github.com/victorarias/attn/pull/{number}"),
        host: "github.com".into(),
        state: "waiting".into(),
        ..PR::default()
    }
}

fn start(mut state: InitialStateMessage, prs: Vec<PR>) -> World {
    state.prs = Some(prs);
    let daemon = super::palette::daemon(state, vec![]);
    daemon.on("mute_pr", |_| ());
    daemon.on("refresh_prs", |_| ());
    let mut world = World::start(daemon);
    world.daemon.emit(attn_protocol::HarnessCatalogMessage {
        harnesses: vec![offered("claude", "Claude Code"), offered("codex", "Codex")],
        ..attn_protocol::HarnessCatalogMessage::new()
    });
    world.settle();
    world
}

fn offered(id: &str, name: &str) -> attn_protocol::Harness {
    attn_protocol::Harness {
        id: id.into(),
        name: name.into(),
        terminal: Some(attn_protocol::HarnessAdapter {
            offered: true,
            installation: "installed".into(),
            ..attn_protocol::HarnessAdapter::default()
        }),
        ..attn_protocol::Harness::default()
    }
}

fn answering(world: &World, cmd: &'static str, action: &'static str, error: Option<&'static str>) {
    world.daemon.on(cmd, move |r| {
        message(PRActionResultMessage {
            action: action.into(),
            id: r["id"].as_str().unwrap().into(),
            success: error.is_none(),
            error: error.map(Into::into),
            ..PRActionResultMessage::new()
        })
    });
}

fn has(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn name(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key)).and_then(|n| n.name)
}

fn press(world: &mut World, action: Action) {
    world.gesture(|app| app.key(chord(action)));
}

fn focused(world: &World) -> Option<String> {
    world.screen().focused().and_then(|n| n.key)
}

fn click(world: &mut World, key: &str) {
    world.gesture(|app| app.click(Target::key(key)));
}

fn prs(world: &World) -> Vec<String> {
    home_listed(world, "home.prs")
}

#[test]
fn home_mutes_an_author_from_one_of_their_prs_and_drops_prs_the_moment_their_repo_or_author_is_muted()
 {
    let mut world = start(
        one_desktop(vec![]),
        vec![
            PR {
                repo: "org/noisy".into(),
                ..pr("p1", 1, "reviewer", "from the noisy repo")
            },
            PR {
                author: "chatty-bot".into(),
                ..pr("p2", 2, "reviewer", "from the noisy author")
            },
            PR {
                muted: true,
                ..pr("p3", 3, "reviewer", "muted on its own")
            },
            pr("p4", 4, "reviewer", "still wanted"),
            PR {
                author: "chatty-bot".into(),
                ..pr("p5", 5, "reviewer", "also from the noisy author")
            },
        ],
    );
    world.daemon.on("mute_author", |_| ());
    assert_eq!(prs(&world), ["p1", "p2", "p4", "p5"]);

    world.daemon.emit(ReposUpdatedMessage {
        repos: Some(vec![RepoState {
            repo: "org/noisy".into(),
            muted: true,
            collapsed: false,
        }]),
        ..ReposUpdatedMessage::new()
    });
    world.settle();
    assert_eq!(prs(&world), ["p2", "p4", "p5"]);

    click(&mut world, "home.pr.p2.mute-author");
    let muted = world.daemon.sent_of("mute_author");
    assert_eq!(muted.len(), 1);
    assert_eq!(muted[0]["author"], "chatty-bot");
    world.daemon.emit(AuthorsUpdatedMessage {
        authors: Some(vec![AuthorState {
            author: "chatty-bot".into(),
            muted: true,
        }]),
        ..AuthorsUpdatedMessage::new()
    });
    world.settle();
    assert_eq!(prs(&world), ["p4"]);
}

fn queued(pr: PR, state: &str, position: i64) -> PR {
    PR {
        merge_queue_state: Some(state.into()),
        merge_queue_position: Some(position),
        ..pr
    }
}

#[test]
fn a_pr_in_the_merge_queue_says_where_and_in_what_state_and_a_pr_outside_it_says_nothing() {
    let mut world = start(
        one_desktop(vec![]),
        vec![
            queued(pr("a1", 1, "author", "waiting its turn"), "QUEUED", 2),
            pr("a2", 2, "author", "not queued"),
            queued(pr("r1", 3, "reviewer", "ready to go"), "MERGEABLE", 1),
        ],
    );
    assert_eq!(
        name(&world, "home.pr.a1.queue").as_deref(),
        Some("In the merge queue #2: waiting (QUEUED)")
    );
    assert_eq!(
        name(&world, "home.pr.r1.queue").as_deref(),
        Some("In the merge queue #1: ready to merge (MERGEABLE)")
    );
    assert!(!has(&world, "home.pr.a2.queue"));

    world.daemon.emit(PRsUpdatedMessage {
        prs: Some(vec![
            queued(
                pr("a1", 1, "author", "waiting its turn"),
                "AWAITING_CHECKS",
                1,
            ),
            pr("a2", 2, "author", "not queued"),
            pr("r1", 3, "reviewer", "ready to go"),
        ]),
        ..PRsUpdatedMessage::new()
    });
    world.settle();
    assert_eq!(
        name(&world, "home.pr.a1.queue").as_deref(),
        Some("In the merge queue #1: awaiting checks (AWAITING_CHECKS)")
    );
    assert!(!has(&world, "home.pr.r1.queue"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn approve_shows_its_check_for_a_moment_and_mute_sends_the_pr() {
    let mut world = start(
        one_desktop(vec![]),
        vec![pr("p1", 1, "reviewer", "review this")],
    );
    answering(&world, "approve_pr", "approve", None);

    click(&mut world, "home.pr.p1.approve");
    assert_eq!(world.daemon.sent_of("approve_pr").len(), 1);
    assert_eq!(world.daemon.sent_of("approve_pr")[0]["id"], "p1");
    assert_eq!(
        name(&world, "home.pr.p1.approve").as_deref(),
        Some("Approved")
    );

    click(&mut world, "home.pr.p1.approve");
    assert_eq!(world.daemon.sent_of("approve_pr").len(), 1);

    world.advance(Duration::from_millis(1600));
    assert_eq!(
        name(&world, "home.pr.p1.approve").as_deref(),
        Some("Approve")
    );
    click(&mut world, "home.pr.p1.mute");
    assert_eq!(world.daemon.sent_of("mute_pr").len(), 1);
    assert_eq!(world.daemon.sent_of("mute_pr")[0]["id"], "p1");
}

#[test]
fn a_muted_pr_leaves_at_once_so_mute_cannot_be_pressed_twice() {
    let mut world = start(
        one_desktop(vec![]),
        vec![
            pr("p1", 1, "reviewer", "noisy"),
            pr("p2", 2, "reviewer", "wanted"),
        ],
    );
    click(&mut world, "home.pr.p1.mute");
    assert_eq!(prs(&world), ["p2"]);
    assert_eq!(world.daemon.sent_of("mute_pr").len(), 1);

    let update = |p1_muted: bool| PRsUpdatedMessage {
        prs: Some(vec![
            PR {
                muted: p1_muted,
                ..pr("p1", 1, "reviewer", "noisy")
            },
            pr("p2", 2, "reviewer", "wanted"),
        ]),
        ..PRsUpdatedMessage::new()
    };
    world.daemon.emit(update(true));
    world.settle();
    world.daemon.emit(update(false));
    world.settle();
    assert_eq!(prs(&world), ["p1", "p2"]);
}

#[test]
fn a_refused_approve_says_why_and_can_be_tried_again() {
    let mut world = start(
        one_desktop(vec![]),
        vec![pr("p1", 1, "reviewer", "review this")],
    );
    answering(
        &world,
        "approve_pr",
        "approve",
        Some("review is not allowed on your own PR"),
    );

    click(&mut world, "home.pr.p1.approve");
    assert_eq!(
        name(&world, "notice.text").as_deref(),
        Some("review is not allowed on your own PR")
    );

    click(&mut world, "home.pr.p1.approve");
    assert_eq!(world.daemon.sent_of("approve_pr").len(), 2);
}

#[test]
fn merge_asks_first_squashes_on_yes_and_takes_the_pr_off_after_its_check() {
    let mut world = start(one_desktop(vec![]), vec![pr("a1", 7, "author", "ship it")]);
    answering(&world, "merge_pr", "merge", None);

    click(&mut world, "home.pr.a1.merge");
    assert_eq!(name(&world, MERGE).as_deref(), Some("Merge PR #7?"));
    click(&mut world, "home.prs.merge.cancel");
    assert!(!has(&world, MERGE));
    assert_eq!(focused(&world).as_deref(), Some("home.pr.a1.merge"));
    assert!(world.daemon.sent_of("merge_pr").is_empty());

    click(&mut world, "home.pr.a1.merge");
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        })
    });
    assert!(!has(&world, MERGE));
    assert!(world.daemon.sent_of("merge_pr").is_empty());

    click(&mut world, "home.pr.a1.merge");
    click(&mut world, "home.prs.merge.confirm");
    assert!(!has(&world, MERGE));
    let sent = world.daemon.sent_of("merge_pr");
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (&sent[0]["id"], &sent[0]["method"]),
        (&"a1".into(), &"squash".into())
    );
    assert!(has(&world, "home.pr.a1"));
    world.advance(Duration::from_millis(1600));
    assert!(!has(&world, "home.pr.a1"));
}

fn home_pr(id: &str, number: i64, role: &str, repo: &str, title: &str) -> PR {
    PR {
        repo: repo.into(),
        ..pr(id, number, role, title)
    }
}

fn home_listed(world: &World, within: &str) -> Vec<String> {
    world
        .screen()
        .descendants(Target::key(within))
        .into_iter()
        .filter_map(|n| n.key?.strip_prefix("home.pr.").map(str::to_owned))
        .filter(|rest| !rest.contains('.'))
        .collect()
}

#[test]
fn opening_a_pr_from_home_marks_it_visited_so_the_daemon_clears_its_new_changes() {
    let updated = PR {
        approved_by_me: true,
        has_new_changes: true,
        ..pr("p1", 1, "reviewer", "changed since approval")
    };
    let mut world = start(one_desktop(vec![]), vec![updated.clone()]);
    world.daemon.on("pr_visited", |_| ());
    assert_eq!(
        name(&world, "home.prs.count").as_deref(),
        Some("1 need attention")
    );

    click(&mut world, "home.pr.p1.role");
    let visited = world.daemon.sent_of("pr_visited");
    assert_eq!(visited.len(), 1);
    assert_eq!(visited[0]["id"], "p1");
    assert_eq!(
        world.opened_links(),
        ["https://github.com/victorarias/attn/pull/1"]
    );

    world.daemon.emit(PRsUpdatedMessage {
        prs: Some(vec![PR {
            has_new_changes: false,
            ..updated
        }]),
        ..PRsUpdatedMessage::new()
    });
    world.settle();
    assert_eq!(
        name(&world, "home.prs.count").as_deref(),
        Some("0 need attention")
    );
    assert!(!has(&world, "home.pr.p1.updated"));
}

/// The harness the user picked in an earlier new-session picker.
const LAST_PICK: (&str, &str) = ("new_session_agent", "claude");

fn with_projects(state: InitialStateMessage) -> InitialStateMessage {
    with_projects_and(state, &[LAST_PICK])
}

fn with_projects_and(mut state: InitialStateMessage, more: &[(&str, &str)]) -> InitialStateMessage {
    state.settings = Some(
        std::iter::once(("projects_directory", "/home/me/projects/"))
            .chain(more.iter().copied())
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect(),
    );
    state
}

/// A pull request whose branch is known, and a daemon that starts its agent.
fn ready_to_check_out(state: InitialStateMessage) -> World {
    let world = start(
        state,
        vec![PR {
            head_branch: Some("feature".into()),
            ..pr("r1", 10, "reviewer", "review this")
        }],
    );
    world.daemon.on("spawn_session", |r| {
        message(SpawnResultMessage {
            id: r["id"].as_str().unwrap().into(),
            success: true,
            ..SpawnResultMessage::new()
        })
    });
    world
}

fn key(world: &mut World, key: Key) {
    world.gesture(|app| {
        app.key(KeyEvent {
            key,
            mods: Mods::default(),
        })
    });
}

/// The harness menu's choices, each with whether it is the last pick and whether it is focused.
fn harness_menu(world: &World) -> Vec<(String, bool, bool)> {
    ["claude", "codex"]
        .into_iter()
        .filter_map(|id| {
            world
                .screen()
                .find(Target::key(format!("harness-menu.{id}")))
        })
        .map(|n| {
            (
                n.name.clone().unwrap_or_default(),
                n.is("checked"),
                n.is("focused"),
            )
        })
        .collect()
}

fn saved_picks(world: &World) -> Vec<serde_json::Value> {
    world
        .daemon
        .sent_of("set_setting")
        .into_iter()
        .filter(|s| s["key"] == "new_session_agent")
        .map(|s| s["value"].clone())
        .collect()
}

#[test]
fn a_new_worktree_session_with_no_harness_picked_yet_asks_which_and_starts_the_one_chosen() {
    let mut world = ready_to_check_out(with_projects_and(one_desktop(vec![]), &[]));

    click(&mut world, "home.pr.r1.new");

    assert_eq!(
        harness_menu(&world),
        [
            ("Claude Code".to_owned(), false, true),
            ("Codex".to_owned(), false, false)
        ]
    );
    for cmd in ["fetch_pr_details", "spawn_session"] {
        assert!(world.daemon.sent_of(cmd).is_empty(), "{cmd}");
    }

    key(&mut world, Key::Down);
    key(&mut world, Key::Enter);

    assert_eq!(saved_picks(&world), [serde_json::json!("codex")]);
    let spawned = world.daemon.sent_of("spawn_session");
    assert_eq!(spawned.len(), 1);
    assert_eq!(spawned[0]["cwd"], "/home/me/projects/attn");
    assert_eq!(spawned[0]["worktree"]["branch"], "origin/feature");
    assert_eq!(spawned[0]["agent"], "codex");
    assert!(harness_menu(&world).is_empty());
}

fn branch_fetched(request: &attn_testkit::Request) -> serde_json::Value {
    message(FetchPRDetailsResultMessage {
        success: true,
        prs: Some(vec![PR {
            head_branch: Some("feature".into()),
            ..pr(
                request["id"].as_str().unwrap(),
                10,
                "reviewer",
                "review this",
            )
        }]),
        ..FetchPRDetailsResultMessage::new()
    })
}

#[test]
fn a_new_worktree_session_from_home_is_one_launch_that_clones_and_checks_out_the_prs_branch() {
    let mut world = start(
        with_projects(one_desktop(vec![])),
        vec![pr("r1", 10, "reviewer", "review this")],
    );
    world
        .daemon
        .on("fetch_pr_details", branch_fetched)
        .on("spawn_session", |r| {
            message(SpawnResultMessage {
                id: r["id"].as_str().unwrap().into(),
                success: true,
                ..SpawnResultMessage::new()
            })
        });

    click(&mut world, "home.pr.r1.new");
    click(&mut world, "home.pr.r1.new");
    world.advance(Duration::from_millis(600));

    assert_eq!(world.daemon.sent_of("fetch_pr_details").len(), 2);
    let spawned = world.daemon.sent_of("spawn_session");
    assert_eq!(spawned.len(), 2, "each open starts its own launch");
    assert_ne!(spawned[0]["id"], spawned[1]["id"]);
    assert_eq!(spawned[0]["cwd"], "/home/me/projects/attn");
    assert_eq!(
        spawned[0]["worktree"],
        serde_json::json!({
            "branch": "origin/feature",
            "existing": true,
            "clone_url": "https://github.com/victorarias/attn.git",
        })
    );
    assert_eq!(spawned[0]["label"], "attn#10");
    assert_eq!(spawned[0]["agent"], "claude");
    assert_eq!(spawned[0]["placement"]["desktop_id"], "d1");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn with_the_resolver_on_a_new_worktree_session_is_one_spawn_naming_the_repository_and_the_branch() {
    let mut world = start(
        with_projects_and(
            one_desktop(vec![]),
            &[LAST_PICK, ("repository_resolver_enabled", "true")],
        ),
        vec![PR {
            head_branch: Some("feature".into()),
            ..pr("r1", 10, "reviewer", "review this")
        }],
    );
    world.daemon.on("spawn_session", |r| {
        message(SpawnResultMessage {
            id: r["id"].as_str().unwrap().into(),
            success: true,
            ..SpawnResultMessage::new()
        })
    });

    click(&mut world, "home.pr.r1.new");

    assert!(world.daemon.sent_of("repository_resolve").is_empty());
    let spawned = world.daemon.sent_of("spawn_session");
    assert_eq!(spawned.len(), 1);
    assert_eq!(spawned[0]["repository"], "github.com/victorarias/attn");
    assert_eq!(spawned[0]["cwd"], "");
    assert!(spawned[0]["host"].is_null());
    assert_eq!(
        spawned[0]["worktree"],
        serde_json::json!({"branch": "origin/feature", "existing": true})
    );
}

#[test]
fn a_new_worktree_session_that_cannot_start_says_why_and_can_be_tried_again() {
    let unknown = pr("r1", 10, "reviewer", "review this");
    let mut world = start(
        with_projects(one_desktop(vec![])),
        vec![PR {
            head_branch: Some("feature".into()),
            ..unknown.clone()
        }],
    );
    world.daemon.on("spawn_session", |r| {
        message(SpawnResultMessage {
            id: r["id"].as_str().unwrap().into(),
            success: false,
            error: Some("the worktree names no branch".into()),
            ..SpawnResultMessage::new()
        })
    });
    click(&mut world, "home.pr.r1.new");
    assert_eq!(
        name(&world, "notice.text").as_deref(),
        Some("the worktree names no branch"),
        "a refused spawn leaves no tile, so a notice says why"
    );

    world.daemon.emit(PRsUpdatedMessage {
        prs: Some(vec![unknown.clone()]),
        ..PRsUpdatedMessage::new()
    });
    world.daemon.on("fetch_pr_details", |_| {
        message(FetchPRDetailsResultMessage {
            success: false,
            error: Some("API rate limit exceeded".into()),
            ..FetchPRDetailsResultMessage::new()
        })
    });
    world.settle();
    click(&mut world, "home.pr.r1.new");
    assert!(
        name(&world, "notice.text")
            .is_some_and(|n| n.contains("Failed to fetch PR details. API rate limit exceeded")),
        "{:?}",
        name(&world, "notice.text")
    );

    world.daemon.on("fetch_pr_details", move |_| {
        message(FetchPRDetailsResultMessage {
            success: true,
            prs: Some(vec![unknown.clone()]),
            ..FetchPRDetailsResultMessage::new()
        })
    });
    click(&mut world, "home.pr.r1.new");
    assert!(
        name(&world, "notice.text")
            .is_some_and(|n| n.contains("PR branch information not available.")),
        "{:?}",
        name(&world, "notice.text")
    );
    assert_eq!(world.daemon.sent_of("spawn_session").len(), 1);
    world.advance(Duration::from_secs(7));
    assert!(!has(&world, "notice.text"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn two_pr_worktree_fetches_answered_out_of_order_each_launch_their_own_branch() {
    let alpha = PR {
        repo: "acme/alpha".into(),
        ..pr("r1", 10, "reviewer", "alpha change")
    };
    let beta = PR {
        repo: "acme/beta".into(),
        ..pr("r2", 20, "reviewer", "beta change")
    };
    let mut world = start(
        with_projects(one_desktop(vec![])),
        vec![alpha.clone(), beta.clone()],
    );
    world.daemon.on("fetch_pr_details", |_| ());
    world.daemon.on("spawn_session", |r| {
        message(SpawnResultMessage {
            id: r["id"].as_str().unwrap().into(),
            success: true,
            ..SpawnResultMessage::new()
        })
    });

    click(&mut world, "home.pr.r1.new");
    click(&mut world, "home.pr.r2.new");
    assert_eq!(world.daemon.sent_of("fetch_pr_details").len(), 2);

    let beta_ready = PR {
        head_branch: Some("beta-fix".into()),
        ..beta.clone()
    };
    world.daemon.emit(FetchPRDetailsResultMessage {
        success: true,
        prs: Some(vec![alpha.clone(), beta_ready.clone()]),
        ..FetchPRDetailsResultMessage::new()
    });
    world.settle();
    assert!(
        !has(&world, "notice.text"),
        "out-of-order fetch for beta must not fail alpha: {:?}",
        name(&world, "notice.text")
    );
    let spawned = world.daemon.sent_of("spawn_session");
    assert_eq!(spawned.len(), 1);
    assert_eq!(spawned[0]["cwd"], "/home/me/projects/beta");
    assert_eq!(spawned[0]["worktree"]["branch"], "origin/beta-fix");

    let alpha_ready = PR {
        head_branch: Some("alpha-fix".into()),
        ..alpha
    };
    world.daemon.emit(FetchPRDetailsResultMessage {
        success: true,
        prs: Some(vec![alpha_ready, beta_ready]),
        ..FetchPRDetailsResultMessage::new()
    });
    world.settle();
    assert!(
        !has(&world, "notice.text"),
        "second fetch for alpha must not fail: {:?}",
        name(&world, "notice.text")
    );
    let spawned = world.daemon.sent_of("spawn_session");
    assert_eq!(spawned.len(), 2);
    assert_eq!(spawned[1]["cwd"], "/home/me/projects/alpha");
    assert_eq!(spawned[1]["worktree"]["branch"], "origin/alpha-fix");
}

fn tour_prs() -> Vec<PR> {
    let at = |id: &str, number, role, author: &str, repo: &str, host: &str, title: &str| PR {
        author: author.into(),
        host: host.into(),
        url: format!("https://{host}/{repo}/pull/{number}"),
        ..home_pr(id, number, role, repo, title)
    };
    let marked = |pr: PR, updated: bool, approved: bool, ci: &str| PR {
        has_new_changes: updated,
        approved_by_me: approved,
        ci_status: Some(ci.into()),
        ..pr
    };
    vec![
        marked(
            at(
                "a1",
                7,
                "author",
                "me",
                "victorarias/attn",
                "github.com",
                "Route every key through the keymap",
            ),
            true,
            false,
            "failure",
        ),
        marked(
            at(
                "r1",
                12,
                "reviewer",
                "someone",
                "org/shop",
                "github.com",
                "Cache the catalog so the storefront answers before the warehouse wakes up",
            ),
            false,
            true,
            "success",
        ),
        marked(
            at(
                "r2",
                31,
                "reviewer",
                "renovate-bot",
                "org/shop",
                "ghe.corp.example",
                "Bump serde",
            ),
            true,
            true,
            "pending",
        ),
        at(
            "r3",
            4,
            "reviewer",
            "someone",
            "org/api",
            "github.com",
            "Add the orders endpoint",
        ),
    ]
}

/// Home with the tour's pull requests, at the default window and text size, or at the smallest
/// window with the largest text.
fn home_at(smallest: bool) -> World {
    home_with(smallest, tour_prs())
}

fn home_with(smallest: bool, prs: Vec<PR>) -> World {
    let mut state = one_desktop(vec![]);
    state.prs = Some(prs);
    if smallest {
        state
            .settings
            .get_or_insert_default()
            .insert("uiScale".to_owned(), "1.5".to_owned());
    }
    let daemon = super::palette::daemon(state, vec![]);
    for cmd in [
        "pr_visited",
        "approve_pr",
        "merge_pr",
        "mute_pr",
        "mute_author",
        "spawn_session",
    ] {
        daemon.on(cmd, |_| ());
    }
    let mut world = if smallest {
        World::start_sized(daemon, (800.0, 600.0))
    } else {
        World::start(daemon)
    };
    press(&mut world, Action::SessionGoToDashboard);
    world.gesture(|app| app.move_to((1.0, 1.0)));
    world.settle();
    world
}

#[test]
fn every_prs_action_keeps_its_key_name_and_tab_stop() {
    let mut world = home_at(false);
    let names = [
        (
            "open",
            "#12 on github.com: Cache the catalog so the storefront answers before the warehouse wakes up",
        ),
        ("new", "New worktree session"),
        (
            "new.harness",
            "Choose the harness for a new worktree session",
        ),
        ("approve", "Approve"),
        ("merge", "Merge"),
        ("mute", "Mute this PR"),
        ("mute-author", "Mute all PRs by someone"),
    ];
    for (action, said) in names {
        assert_eq!(
            name(&world, &format!("home.pr.r1.{action}")).as_deref(),
            Some(said),
            "{action}"
        );
    }
    assert_eq!(
        name(&world, "home.prs.repo.org/shop.mute").as_deref(),
        Some("Mute all PRs from this repo")
    );
    world.gesture(|app| app.update(|_, tx| tx.focus("home.pr.r1.open".to_owned(), true)));
    let mut stops = vec![focused(&world)];
    for _ in 0..7 {
        world.gesture(|app| {
            app.key(KeyEvent {
                key: Key::Tab,
                mods: Mods::default(),
            })
        });
        stops.push(focused(&world));
    }
    let r1 = |part: &str| Some(format!("home.pr.r1.{part}"));
    assert_eq!(
        stops,
        [
            r1("open"),
            r1("new"),
            r1("new.harness"),
            r1("approve"),
            r1("merge"),
            r1("mute"),
            r1("mute-author"),
            Some("home.pr.r2.open".to_owned()),
        ]
    );
}
