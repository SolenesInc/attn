use attn_protocol::{Desktop, DesktopPane, ProfileArrangementChangedMessage, ProfileID};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Request, Target, World, message};
use serde_json::{Value, json};

use super::*;

const DESKTOP: &str = "work/desktop_1";

pub(super) fn seed_tile(id: &str) -> Value {
    json!({
        "type": "tile",
        "tile_id": "t",
        "tile_kind": "seed",
        "tile_params": id,
    })
}

pub(super) fn desktop(tree: Value, revision: i64) -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: ProfileID::new(PROFILE),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: tree.to_string(),
        active_pane_id: "a".into(),
        panes: vec![DesktopPane {
            desktop_id: DESKTOP.into(),
            pane_id: "a".into(),
            runtime_id: attn_protocol::TerminalID::new("r-a"),
            session_id: attn_protocol::SessionID::new("agent"),
            kind: attn_protocol::LayoutPaneKind::Agent,
            ..DesktopPane::default()
        }],
        revision,
        ..Desktop::default()
    }
}

pub(super) fn profile() -> Profile {
    Profile {
        id: ProfileID::new(PROFILE),
        name: "Work".into(),
        current_desktop_id: DESKTOP.into(),
        ..Profile::default()
    }
}

/// A desktop holding an agent beside a tile of seed `id`, over a garden of `seeds`, with a
/// daemon that answers reads through `read`.
pub(super) fn start(
    id: &str,
    seeds: Vec<Seed>,
    read: impl Fn(&Request) -> Value + Send + Sync + 'static,
) -> World {
    let daemon = Daemon::scripted().state(InitialStateMessage {
        profiles: Some(vec![profile()]),
        desktops: Some(vec![desktop(row(vec![pane("a"), seed_tile(id)]), 1)]),
        ..initial(seeds, vec![session("agent", "Agent a")])
    });
    daemon.on("seed_document_get", read);
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    world
}

pub(super) fn document(
    request: &Request,
    seed: Seed,
    children: Vec<Seed>,
    notes: &[&str],
) -> Value {
    message(SeedDocumentGetResultMessage {
        request_id: request["request_id"].as_str().unwrap().into(),
        success: true,
        document: Some(SeedDocument {
            notes: notes
                .iter()
                .map(|n| SeedNote {
                    id: (*n).into(),
                    seed_id: seed.id.clone(),
                    kind: "note".into(),
                    body: format!("{n} body"),
                    author: ActorView {
                        name: "the user".into(),
                        r#ref: attn_protocol::ActorRef::new("user"),
                    },
                    created_at: "2026-11-13T09:00:00Z".into(),
                    ..SeedNote::default()
                })
                .collect(),
            notes_total: notes.len() as i64,
            seed,
            children,
            ..SeedDocument::default()
        }),
        ..SeedDocumentGetResultMessage::new()
    })
}

/// A desktop beside a tile of a seed whose body is `body`.
pub(in crate::wire) fn linking(body: String) -> World {
    let linked = move || with(seed("s-link13", "Links"), |s| s.body.clone_from(&body));
    let held = linked();
    let mut world = start("s-link13", vec![held], move |request| {
        document(request, linked(), Vec::new(), &[])
    });
    world.settle();
    world
}

/// What the tile shows, as assistive tech reads it, in reading order.
fn shown(world: &World) -> Vec<String> {
    world
        .screen()
        .descendants(Target::key("tile.t"))
        .into_iter()
        .filter_map(|n| n.name.or(n.value))
        .collect()
}

fn titled(world: &World, key: &str) -> Option<String> {
    world.screen().get(Target::key(key)).name
}

pub(super) fn cache() -> Seed {
    with(seed("s-cache1", "Cache store migration"), |s| {
        s.body = "Move the cache to Postgres.".into()
    })
}

#[test]
fn a_long_diagram_runs_left_to_right_across_a_wide_tile() {
    let steps = [
        "Read", "Parse", "Check", "Plan", "Build", "Test", "Pack", "Ship",
    ];
    let chain = steps.map(|s| format!("{s}[{s} the change]")).join(" --> ");
    let planned = with(cache(), |s| {
        s.body = format!("```mermaid\nflowchart LR\n  {chain}\n```\n");
    });
    let read = planned.clone();
    let mut world = start("s-cache1", vec![planned], move |r| {
        document(r, read.clone(), Vec::new(), &[])
    });
    world.resize((4400.0, 900.0));
    world.settle();
    let drawn = world.runtime().elements();
    let at = |step: &str| {
        let words = format!("{step} the change");
        (drawn.iter())
            .find(|e| e.text.as_deref() == Some(&*words))
            .unwrap_or_else(|| panic!("no step {words:?}:\n{}", world.screen()))
            .rect
    };
    let places = steps.map(at);
    assert!(
        places
            .windows(2)
            .all(|p| p[0][0] < p[1][0] && p[0][1] == p[1][1]),
        "{places:?}"
    );
}

#[test]
fn a_seed_the_garden_does_not_hold_shows_once_the_daemon_reads_it_and_a_failed_read_says_why() {
    let archived_parent = closed(plot("s-aplt99", "Archived Parent", ""), "harvested");
    let archived_blocker = closed(seed("s-ablk99", "Archived Blocker"), "harvested");
    let archived_seed = with(
        closed(
            part_of("s-aplt99", "s-old111", "An older seed"),
            "harvested",
        ),
        |s| s.edges.push(edge("blocks", "s-ablk99")),
    );
    let (doc_seed, doc_parent, doc_blocker) = (archived_seed, archived_parent, archived_blocker);
    let mut world = start("s-old111", Vec::new(), move |r| {
        message(SeedDocumentGetResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            document: Some(SeedDocument {
                seed: doc_seed.clone(),
                ancestors: Some(vec![doc_parent.clone()]),
                related: Some(vec![doc_blocker.clone()]),
                ..SeedDocument::default()
            }),
            ..SeedDocumentGetResultMessage::new()
        })
    });
    let seen = shown(&world);
    assert!(seen.contains(&"An older seed".to_owned()), "{seen:?}");
    assert_eq!(titled(&world, "tile.t").as_deref(), Some("An older seed"));
    assert_eq!(
        titled(&world, &format!("sidebar.tile.{DESKTOP}.t")).as_deref(),
        Some("Open An older seed")
    );
    assert_eq!(
        titled(&world, "seed-tile.t.back").as_deref(),
        Some("Back to Archived Parent")
    );
    assert!(
        world
            .screen()
            .descendants(Target::key("seed-tile.t.related"))
            .iter()
            .any(|n| n.name.as_deref() == Some("Archived Blocker"))
    );
    world.gesture(|app| app.click(Target::key("seed-tile.t.open-garden")));
    assert_eq!(
        titled(&world, "garden.head.title").as_deref(),
        Some("An older seed")
    );
    assert!(world.runtime_is_at_rest());

    let other_profile = with(seed("s-other1", "Other profile seed"), |s| {
        s.profile_id = ProfileID::new("personal");
    });
    let world = start("s-other1", Vec::new(), move |r| {
        document(r, other_profile.clone(), Vec::new(), &[])
    });
    assert!(
        world
            .screen()
            .find(Target::key("seed-tile.t.open-garden"))
            .is_none()
    );
    assert!(world.runtime_is_at_rest());

    let world = start("s-gone11", Vec::new(), |r| document_reply(r, None));
    let seen = shown(&world);
    assert!(
        seen.contains(&"seed \"s-gone11\" not found".to_owned()),
        "{seen:?}"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_plot_tile_walks_to_a_child_in_place_and_opens_in_the_garden() {
    let crown = plot("s-plot11", "Native app", "");
    let child = part_of("s-plot11", "s-kid111", "Garden unit");
    let (c, k) = (crown.clone(), child.clone());
    let mut world = start("s-plot11", vec![crown.clone(), child.clone()], move |r| {
        if r["seed_id"] == "s-plot11" {
            document(r, c.clone(), vec![k.clone()], &[])
        } else {
            document(r, k.clone(), Vec::new(), &["unit note"])
        }
    });

    world.gesture(|app| app.click(Target::key("seed-tile.t.plot.s-kid111")));
    let moves = world.daemon.sent_of("desktop_update_tile");
    assert_eq!(moves.len(), 1);
    assert_eq!(
        (
            &moves[0]["desktop_id"],
            &moves[0]["tile_id"],
            &moves[0]["tile_params"]
        ),
        (&json!(DESKTOP), &json!("t"), &json!("s-kid111"))
    );

    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: profile(),
        desktops: vec![desktop(row(vec![pane("a"), seed_tile("s-kid111")]), 2)],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    let seen = shown(&world);
    assert!(seen.contains(&"unit note body".to_owned()), "{seen:?}");
    assert_eq!(titled(&world, "tile.t").as_deref(), Some("Garden unit"));

    world.gesture(|app| app.click(Target::key("seed-tile.t.back")));
    assert_eq!(
        titled(&world, "seed-tile.t.back").as_deref(),
        Some("Back to Native app")
    );
    let moves = world.daemon.sent_of("desktop_update_tile");
    assert_eq!(moves.last().unwrap()["tile_params"], "s-plot11");

    world.gesture(|app| app.click(Target::key("seed-tile.t.open-garden")));
    assert_eq!(
        titled(&world, "garden.head.title").as_deref(),
        Some("Garden unit")
    );
    world.advance(std::time::Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_seed_tile_hands_its_seed_over_and_leaves_the_keyboard_with_the_agent() {
    let held = with(cache(), |s| {
        s.continuation = Some(attn_protocol::SeedContinuation {
            agent: "claude".into(),
            cwd: "/tmp/placed".into(),
            handover_placement: "reuse_cwd".into(),
            directory_state: "present".into(),
            ..attn_protocol::SeedContinuation::default()
        })
    });
    let read = held.clone();
    let mut world = start("s-cache1", vec![held], move |r| {
        document(r, read.clone(), Vec::new(), &[])
    });
    world.daemon.on("delegate", |r| {
        message(attn_protocol::DelegateResultMessage {
            request_id: r["request_id"].as_str().map(str::to_owned),
            success: true,
            result: Some(attn_protocol::DelegateResult {
                session_id: attn_protocol::SessionID::new("agent"),
                ..attn_protocol::DelegateResult::default()
            }),
            ..attn_protocol::DelegateResultMessage::new()
        })
    });

    world.gesture(|app| app.click(Target::key("seed-tile.t.handover.open")));
    world.gesture(|app| app.type_text("Pick up the cache work."));
    key_with(
        &mut world,
        Key::Enter,
        Mods {
            cmd: true,
            ..Mods::default()
        },
    );

    assert_eq!(world.daemon.sent_of("delegate").len(), 1);
    assert!(
        world
            .screen()
            .find(Target::key("seed-tile.t.handover.form"))
            .is_none()
    );
    assert_ne!(
        focused(&world).and_then(|n| n.key).as_deref(),
        Some("seed-tile.t.handover.open")
    );
    assert!(sleeps_once_its_timers_run(&mut world));
}

fn plan() -> Seed {
    with(seed("s-plan11", "Plan the reader"), |s| {
        s.body = "# Rendered plan\n\nThe steps.".into()
    })
}

fn press_a_shared_checks_seed(update_tile: impl Fn(&Request) -> Value + Send + 'static) -> World {
    let leaf = with(part_of("s-plot11", "s-leaf11", "The view"), |s| {
        s.checks = Some(vec![attn_protocol::SeedCheck {
            id: "C4".into(),
            text: "CI is green on the head.".into(),
            state: "open".into(),
            from: Some("s-plot11".into()),
            ..attn_protocol::SeedCheck::default()
        }])
    });
    let crown = with(plot("s-plot11", "The monitor plot", ""), |s| {
        s.body = "# A long plan".into();
        s.shared_checks = Some(vec![attn_protocol::SeedSharedCheck {
            id: "C4".into(),
            text: "CI is green on the head.".into(),
            seeds: vec![attn_protocol::SeedCheckRollupEntry {
                seed_id: "s-leaf11".into(),
                state: "open".into(),
                has_report: false,
            }],
            ..attn_protocol::SeedSharedCheck::default()
        }]);
    });
    let (read_crown, read_leaf) = (crown.clone(), leaf.clone());
    let mut world = start("s-plot11", vec![crown.clone()], move |r| {
        if r["seed_id"] == "s-leaf11" {
            document(r, read_leaf.clone(), Vec::new(), &[])
        } else {
            document(r, read_crown.clone(), vec![read_leaf.clone()], &[])
        }
    });
    world.daemon.emit(attn_protocol::GardenSeedsChangedMessage {
        profile_id: ProfileID::new(PROFILE),
        order: vec!["s-plot11".into(), "s-leaf11".into()],
        seeds: vec![leaf],
        total: 2,
        ..attn_protocol::GardenSeedsChangedMessage::new()
    });
    world.settle();
    world.daemon.on("desktop_update_tile", update_tile);

    world.gesture(|app| {
        app.click(Target::role("button").name("C4 CI is green on the head. · 0 of 1 confirmed"))
    });
    world.gesture(|app| app.click(Target::role("button").name("The view · planted · open")));
    let updated = world.daemon.sent_of("desktop_update_tile");
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0]["tile_params"], "s-leaf11");
    world
}

fn walk_the_tile_to(world: &mut World, seed: &str, revision: i64) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: profile(),
        desktops: vec![desktop(row(vec![pane("a"), seed_tile(seed)]), revision)],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

fn focused_name(world: &World) -> Option<String> {
    world.screen().focused().and_then(|n| n.name)
}

#[test]
fn focuses_an_inheriting_seeds_check_from_a_plot_tiles_shared_check_row_unless_the_tile_refused_the_walk()
 {
    let mut world = press_a_shared_checks_seed(
        |r| json!({"event": "desktop_update_tile_result", "request_id": r["request_id"], "success": false, "error": "no"}),
    );
    assert!(shows(&world, "Could not open the seed: no"));

    walk_the_tile_to(&mut world, "s-leaf11", 2);

    assert!(
        world
            .screen()
            .find(Target::role("button").name("Confirm C4"))
            .is_some()
    );
    assert_ne!(focused_name(&world).as_deref(), Some("Confirm C4"));
    world.advance(std::time::Duration::from_secs(6));
    assert!(world.runtime_is_at_rest());

    walk_the_tile_to(&mut world, "s-plot11", 3);
    world.daemon.on("desktop_update_tile", |_| Value::Null);
    world.gesture(|app| app.click(Target::role("button").name("The view · planted · open")));
    let updated = world.daemon.sent_of("desktop_update_tile");
    assert_eq!(updated.len(), 2);
    assert_eq!(updated[1]["tile_params"], "s-leaf11");

    walk_the_tile_to(&mut world, "s-leaf11", 4);

    assert_eq!(focused_name(&world).as_deref(), Some("Confirm C4"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn refreshes_a_seed_tile_on_garden_changes_that_carry_no_seed_with_one_read_at_a_time_and_on_reconnect()
 {
    let notes = std::sync::Arc::new(std::sync::Mutex::new(vec!["before the keep pass"]));
    let said = notes.clone();
    let mut world = start("s-plan11", vec![plan()], move |r| {
        document(r, plan(), Vec::new(), &said.lock().unwrap())
    });
    let changed = |world: &mut World| {
        world.daemon.emit(attn_protocol::GardenSeedsChangedMessage {
            profile_id: ProfileID::new(PROFILE),
            order: vec!["s-plan11".into()],
            seeds: Vec::new(),
            total: 1,
            ..attn_protocol::GardenSeedsChangedMessage::new()
        });
        world.settle();
    };
    let kept_changed = |world: &mut World| {
        world
            .daemon
            .emit(json!({"event": "kept_conversations_changed"}));
        world.settle();
    };
    let reads = |world: &World| world.daemon.sent_of("seed_document_get");

    world.daemon.on("seed_document_get", |_: &Request| ());
    kept_changed(&mut world);
    assert_eq!(reads(&world).len(), 1);
    changed(&mut world);
    let unanswered = reads(&world)[1].clone();
    changed(&mut world);
    assert_eq!(reads(&world).len(), 2);

    *notes.lock().unwrap() = vec!["after the keep pass"];
    let said = notes.clone();
    world.daemon.on("seed_document_get", move |r: &Request| {
        document(r, plan(), Vec::new(), &said.lock().unwrap())
    });
    world.daemon.reply_to(
        &unanswered,
        document(
            &unanswered,
            plan(),
            Vec::new(),
            &["before the garden changed"],
        ),
    );
    world.settle();
    let seen = shown(&world);
    assert!(
        seen.contains(&"after the keep pass body".to_owned()),
        "{seen:?}"
    );
    assert_eq!(reads(&world).len(), 3);
    assert!(reads(&world).iter().all(|r| r["seed_id"] == "s-plan11"));

    *notes.lock().unwrap() = vec!["after reconnect"];
    world.reconnect();
    let seen = shown(&world);
    assert!(
        seen.contains(&"after reconnect body".to_owned()),
        "{seen:?}"
    );
    assert_eq!(reads(&world).len(), 4);
    assert!(sleeps_once_its_timers_run(&mut world));
}

#[test]
fn a_seed_tile_copies_and_opens_a_file_its_body_links_as_the_seeds_own_file() {
    let linked = || {
        with(seed("s-link11", "Linked plan"), |s| {
            s.body = "Read [the report](report.pdf), not [the script](run.command).\n\n\
                      Watch [the scene](demo.mp4#t=12).\n\n\
                      Then [the notes](notes.md) and [the plan](file:///repo/plan.md).\n"
                .into()
        })
    };
    let daemon = Daemon::scripted().state(InitialStateMessage {
        profiles: Some(vec![profile()]),
        desktops: Some(vec![desktop(
            row(vec![pane("a"), seed_tile("s-link11")]),
            1,
        )]),
        ..initial(vec![linked()], vec![session("agent", "Agent a")])
    });
    daemon.on("seed_document_get", move |r| {
        document(r, linked(), Vec::new(), &[])
    });
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    world.settle();

    for (link, path) in [
        ("the report", "/notebook/seeds/s-link11/report.pdf"),
        ("the script", "/notebook/seeds/s-link11/run.command"),
        ("the scene", "/notebook/seeds/s-link11/demo.mp4"),
    ] {
        world.gesture(|app| app.right_click(Target::role("link").name(link)));
        crate::wire::terminal_blocks::pick(&mut world, "copy");
        world.settle();
        assert_eq!(
            crate::wire::terminal_view::copied(&mut world).as_deref(),
            Some(path),
            "copying {link} copies the file's path, as opening it finds it"
        );
    }
    assert!(world.opened_links().is_empty(), "copying opens nothing");
    assert!(world.runtime_is_at_rest());

    world.gesture(|app| app.click(Target::role("link").name("the report")));
    world.settle();

    let opened = world.daemon.sent_of("file_bring");
    assert_eq!(
        opened[0]["address"],
        json!({"seed_file": {"seed_id": "s-link11", "filename": "report.pdf"}})
    );
    assert_eq!(
        world.opened_links(),
        vec!["file:///notebook/seeds/s-link11/report.pdf".to_owned()]
    );

    world.gesture(|app| app.click(Target::role("link").name("the scene")));
    world.settle();
    assert_eq!(
        world.opened_links(),
        vec!["file:///notebook/seeds/s-link11/demo.mp4".to_owned()]
    );

    for link in ["the notes", "the plan"] {
        world.gesture(|app| app.click(Target::role("link").name(link)));
        world.settle();
    }
    let read: Vec<_> = (world.daemon.sent_of("open_markdown").iter())
        .map(|sent| sent["path"].clone())
        .collect();
    assert_eq!(read, ["/notebook/seeds/s-link11/notes.md", "/repo/plan.md"]);
    assert!(world.opened_links().is_empty());
}

#[test]
fn a_seed_tile_open_before_its_machine_joins_a_home_opens_the_homes_file_not_the_one_here() {
    let disk = tempfile::tempdir().unwrap();
    let report = disk.path().canonicalize().unwrap().join("report.pdf");
    std::fs::write(&report, "%PDF").unwrap();
    let url = format!("file://{}", report.display());
    let body = format!("Read [the report]({url}) first.\n");
    let linked = move || {
        let body = body.clone();
        with(seed("s-link12", "Linked plan"), move |s| s.body = body)
    };
    let daemon = Daemon::scripted().state(InitialStateMessage {
        profiles: Some(vec![profile()]),
        desktops: Some(vec![desktop(
            row(vec![pane("a"), seed_tile("s-link12")]),
            1,
        )]),
        ..initial(vec![linked()], vec![session("agent", "Agent a")])
    });
    daemon.on("seed_document_get", move |r| {
        document(r, linked(), Vec::new(), &[])
    });
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    world.settle();
    world.gesture(|app| app.click(Target::role("link").name("the report")));
    world.settle();
    assert_eq!(world.opened_links(), vec![url]);

    world.daemon.starts_relaying_to("mac", "oma");
    world.reconnect();
    world.gesture(|app| app.click(Target::role("link").name("the report")));
    world.settle();

    assert_eq!(world.opened_links(), ["file:///brought/report.pdf"]);
}

#[test]
fn find_in_a_seed_tile_gives_the_keyboard_back_to_the_agent() {
    for by_keys in [false, true] {
        let shown = with(seed("s-tile1", "Tile seed"), |s| {
            s.body = "A needle in the plan.".into();
        });
        let read = shown.clone();
        let mut world = start("s-tile1", vec![shown], move |r| {
            document(r, read.clone(), Vec::new(), &[])
        });
        world.settle();
        world.gesture(|d| d.click(Target::key("tile.t.header")));
        super::super::keys::press(&mut world, &attn_app::Action::TerminalFind);
        world.settle();
        world.gesture(|d| d.type_text("needle"));
        assert_eq!(
            world.screen().focused().and_then(|n| n.key).as_deref(),
            Some("seed-tile.t.viewport.find.input")
        );
        if by_keys {
            super::super::keys::press(&mut world, &attn_app::Action::TerminalFocusLeft);
        } else {
            world.gesture(|d| d.click(Target::role("group").name("Agent a")));
        }
        world.gesture(|d| d.type_text("hi"));
        let typed: String = world
            .daemon
            .sent_of("pty_input")
            .iter()
            .map(|r| r["data"].as_str().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(typed, "hi", "by keys {by_keys}");
        world.advance(std::time::Duration::from_secs(5));
        assert!(world.runtime_is_at_rest());
    }
}

#[test]
fn a_seed_is_where_it_was_left_in_the_first_frame_that_shows_it_again() {
    const VIEW: &str = "seed-tile.t.viewport";
    let planned = |above: &str| {
        let body: String = (0..80)
            .map(|n| format!("Paragraph {n} of a long plan.\n\n"))
            .collect();
        with(cache(), |s| s.body = format!("{above}{body}"))
    };
    let notes: Vec<String> = (0..40).map(|n| format!("n{n}")).collect();
    let away = || Desktop {
        id: "work/desktop_2".into(),
        name: "Desktop 2".into(),
        shortcut_slot: Some(2),
        order_key: "2".into(),
        ..desktop(row(vec![pane("a")]), 1)
    };
    let to = |current: &str| ProfileArrangementChangedMessage {
        profile: Profile {
            current_desktop_id: current.into(),
            ..profile()
        },
        desktops: vec![
            desktop(row(vec![pane("a"), seed_tile("s-cache1")]), 1),
            away(),
        ],
        ..ProfileArrangementChangedMessage::new()
    };
    let top = |world: &World, starts: &str| {
        let elements = world.runtime().elements();
        let shown = || elements.iter().filter(|e| !e.exiting);
        let view = shown()
            .find(|e| e.key.as_deref() == Some(VIEW))
            .expect("the seed");
        let inside = format!("{}/", view.path);
        shown()
            .filter(|e| e.path.starts_with(&inside) && e.rect[1] + e.rect[3] > view.rect[1] + 0.5)
            .filter_map(|e| Some((e.text.clone()?, e.rect[1] - view.rect[1])))
            .filter(|(words, _)| words.starts_with(starts))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .expect("what the page shows")
    };
    for (case, y, starts) in [
        ("its plan", 900.0, "Paragraph"),
        ("between two paragraphs", 905.0, "Paragraph"),
        ("between two others", 925.0, "Paragraph"),
        ("its log", 4600.0, "n"),
    ] {
        let said = notes.clone();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(planned("")));
        let read = seen.clone();
        let mut world = start("s-cache1", vec![planned("")], move |r| {
            let notes: Vec<&str> = said.iter().map(String::as_str).collect();
            document(r, read.lock().unwrap().clone(), Vec::new(), &notes)
        });
        world.settle();
        world.gesture(|d| {
            d.update(move |_, tx| {
                tx.instant();
                tx.scroll_to_y(VIEW, y);
            })
        });
        world.advance(std::time::Duration::from_secs(2));
        let was = top(&world, starts);
        assert!(was.1 < 80.0, "{case}: {was:?}");

        world.daemon.emit(to("work/desktop_2"));
        world.settle();
        assert_eq!(world.screen().scrolled(Target::key(VIEW)), None, "{case}");
        world.deliver_one_frame(to(DESKTOP));
        assert_eq!(top(&world, starts), was, "{case}: the first frame");
        world.settle();
        world.advance(std::time::Duration::from_secs(2));
        assert_eq!(top(&world, starts), was, "{case}: at rest");
        assert!(world.runtime_is_at_rest(), "{case}");

        world.daemon.emit(to("work/desktop_2"));
        world.settle();
        let longer = with(planned("Added above.\n\nAnd this too.\n\n"), |s| s.rev = 2);
        *seen.lock().unwrap() = longer.clone();
        world.daemon.emit(attn_protocol::GardenSeedsChangedMessage {
            profile_id: ProfileID::new(PROFILE),
            seeds: vec![longer],
            ..attn_protocol::GardenSeedsChangedMessage::new()
        });
        world.settle();
        world.daemon.emit(to(DESKTOP));
        world.settle();
        assert_eq!(top(&world, starts), was, "{case}: text above grew");
    }
}
