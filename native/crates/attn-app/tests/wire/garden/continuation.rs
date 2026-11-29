use attn_protocol::{
    Desktop, DesktopPane, GardenSeedsChangedMessage, InitialStateMessage, OpenSeedResultMessage,
    OutpostInfo, OutpostsUpdatedMessage, Profile, ProfileArrangementChangedMessage,
    SeedContinuation, SeedResumeResultMessage, SeedSendToChiefResultMessage,
};
use attn_testkit::{Request, Target, World, tree};
use serde_json::json;

use super::*;

fn continued(continuation: SeedContinuation) -> Seed {
    with(seed("s-cont11", "Cache store migration"), |s| {
        s.rev = 3;
        s.continuation = Some(continuation)
    })
}

fn resumable() -> SeedContinuation {
    SeedContinuation {
        resume_available: true,
        directory_state: "present".into(),
        ..SeedContinuation::default()
    }
}

fn chief() -> Session {
    Session {
        chief_of_staff: Some(true),
        ..session("chief1", "Chief")
    }
}

fn notice(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("notice.text"))
        .and_then(|n| n.name)
}

fn button(world: &World, name: &str) -> bool {
    world
        .screen()
        .find(Target::role("button").name(name))
        .is_some()
}

fn resume_reply(error: Option<&'static str>) -> impl Fn(&Request) -> Value + Send + Sync {
    move |r: &Request| {
        message(SeedResumeResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: error.is_none(),
            error: error.map(str::to_owned),
            session_id: error.is_none().then(|| "tender".to_owned()),
            ..SeedResumeResultMessage::new()
        })
    }
}

#[test]
fn resumes_a_seeds_agent_and_goes_to_the_session_the_daemon_reopened() {
    let world_daemon = daemon(vec![continued(resumable())], Vec::new());
    world_daemon.on("seed_resume", resume_reply(None));
    let mut world = open_garden_with(world_daemon);
    open_row(&mut world, "Cache store migration");

    click(&mut world, "Resume");

    let resumed = world.daemon.sent_of("seed_resume");
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0]["seed_id"], "s-cont11");
    let shown = world.daemon.sent_of("desktop_show_session");
    assert_eq!(shown.last().unwrap()["session_id"], "tender");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn says_why_the_daemon_could_not_resume_a_seeds_agent() {
    let world_daemon = daemon(vec![continued(resumable())], Vec::new());
    world_daemon.on(
        "seed_resume",
        resume_reply(Some("seed has no agent session to reopen")),
    );
    let mut world = open_garden_with(world_daemon);
    open_row(&mut world, "Cache store migration");

    click(&mut world, "Resume");

    assert_eq!(
        notice(&world).as_deref(),
        Some("seed has no agent session to reopen")
    );
    assert!(world.daemon.sent_of("desktop_show_session").is_empty());
    world.advance(std::time::Duration::from_secs(7));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn offers_resume_only_while_the_agent_can_come_back_and_names_an_unreachable_outpost() {
    let mut world = open_garden(vec![continued(SeedContinuation {
        resume_available: false,
        resume_reason: Some("the original conversation is no longer available".into()),
        ..resumable()
    })]);
    open_row(&mut world, "Cache store migration");
    assert!(!button(&world, "Resume"));

    let mut world = open_garden(vec![continued(SeedContinuation {
        resume_available: false,
        directory_state: "unreachable".into(),
        outpost: Some("studio".into()),
        resume_reason: Some("outpost \"studio\" is unreachable".into()),
        ..resumable()
    })]);
    open_row(&mut world, "Cache store migration");
    let resume = world
        .screen()
        .get(Target::role("button").name("Resume on studio"));
    assert!(resume.is("disabled"), "{resume:?}");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn sends_a_seed_to_the_chief_with_the_users_note_once_the_profile_has_a_chief() {
    let mut world = open_garden(vec![continued(resumable())]);
    open_row(&mut world, "Cache store migration");
    assert!(!button(&world, "Send to Chief"));

    let world_daemon = daemon(vec![continued(resumable())], vec![chief()]);
    world_daemon.on("seed_send_to_chief", |r: &Request| {
        message(SeedSendToChiefResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            ..SeedSendToChiefResultMessage::new()
        })
    });
    let mut world = open_garden_with(world_daemon);
    open_row(&mut world, "Cache store migration");
    click(&mut world, "Send to Chief");
    assert_eq!(
        focused(&world).and_then(|n| n.name).as_deref(),
        Some("What should Chief know? (optional)")
    );
    world.gesture(|app| app.type_text("It needs a Mac."));
    key(&mut world, Key::Enter);
    assert!(world.daemon.sent_of("seed_send_to_chief").is_empty());
    key_with(
        &mut world,
        Key::Enter,
        Mods {
            cmd: true,
            ..Mods::default()
        },
    );

    let sent = world.daemon.sent_of("seed_send_to_chief");
    assert_eq!(
        (
            &sent[0]["seed_id"],
            &sent[0]["expected_rev"],
            &sent[0]["guidance"]
        ),
        (&json!("s-cont11"), &json!(3), &json!("It needs a Mac."))
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.chief.form"))
            .is_none()
    );
    assert_eq!(
        focused(&world).and_then(|n| n.key).as_deref(),
        Some("garden.chief.open")
    );
    assert!(world.runtime_is_at_rest());
}

const DESKTOP: &str = "work/desktop_1";

fn agent_pane(pane: &str, session: &str) -> DesktopPane {
    DesktopPane {
        desktop_id: DESKTOP.into(),
        pane_id: pane.into(),
        runtime_id: format!("r-{pane}"),
        session_id: session.into(),
        kind: "agent".into(),
        ..DesktopPane::default()
    }
}

fn seed_tile(session: &str) -> Value {
    json!({
        "type": "tile",
        "tile_id": "tile-seed",
        "tile_kind": "seed",
        "tile_params": "s-cont11",
        "tile_session_id": session,
    })
}

fn profile() -> Profile {
    Profile {
        id: PROFILE.into(),
        name: "Work".into(),
        current_desktop_id: DESKTOP.into(),
        ..Profile::default()
    }
}

/// Agent `s1`'s pane with the tiles of `tiles` docked beside it, and `active` the pane the
/// desktop acts on.
fn desktop(tiles: Vec<Value>, active: &str) -> Desktop {
    let tree = if tiles.is_empty() {
        tree::pane("a")
    } else {
        tree::row(
            std::iter::once(tree::pane("a"))
                .chain(tiles)
                .collect::<Vec<_>>(),
        )
    };
    Desktop {
        id: DESKTOP.into(),
        profile_id: PROFILE.into(),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: tree.to_string(),
        active_pane_id: active.into(),
        panes: vec![agent_pane("a", "s1")],
        revision: 1,
        ..Desktop::default()
    }
}

/// `desktop(tiles, active)` as the current desktop, then the garden over it, open on its seed.
fn on_desktop(tiles: Vec<Value>, active: &str, sessions: Vec<Session>) -> World {
    let world_daemon = Daemon::scripted().state(InitialStateMessage {
        profiles: Some(vec![profile()]),
        desktops: Some(vec![desktop(tiles, active)]),
        ..initial(vec![continued(resumable())], sessions)
    });
    let known = continued(resumable());
    world_daemon.on("seed_document_get", move |r: &Request| {
        document_reply(r, Some(known.clone()))
    });
    let mut world = World::start_sized(world_daemon, (1248.0, 800.0));
    world.open_desktop();
    world.gesture(|app| app.key(board()));
    open_row(&mut world, "Cache store migration");
    world
}

#[test]
fn opens_a_seed_as_a_tile_beside_the_session_the_user_is_in_and_shows_it() {
    let mut world = on_desktop(Vec::new(), "a", vec![session("s1", "Agent a")]);
    let docked = desktop(vec![seed_tile("s1")], "a");
    world.daemon.on("open_seed", move |r: &Request| {
        vec![
            message(OpenSeedResultMessage {
                request_id: r["request_id"].as_str().map(str::to_owned),
                success: true,
                seed_id: "s-cont11".into(),
                desktop_id: Some(DESKTOP.into()),
                tile_id: Some("tile-seed".into()),
                ..OpenSeedResultMessage::new()
            }),
            message(ProfileArrangementChangedMessage {
                profile: profile(),
                desktops: vec![Desktop {
                    revision: 2,
                    ..docked.clone()
                }],
                ..ProfileArrangementChangedMessage::new()
            }),
        ]
    });

    click(&mut world, "Open as tile");

    let opened = world.daemon.sent_of("open_seed");
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["seed_id"], "s-cont11");
    assert_eq!(opened[0]["session_id"], "s1");
    assert!(opened[0].get("standalone").is_none());
    let leaves = world.daemon.sent_of("desktop_show_leaf");
    assert_eq!(leaves.last().unwrap()["leaf_id"], "tile-seed");
    assert_eq!(shown(&world), "closed");
    let window = world.automate("state", json!({"of": "window"})).unwrap();
    assert_eq!(window["keyboard"]["pane"], "tile-seed");
    assert!(sleeps_once_its_timers_run(&mut world));
}

#[test]
fn a_stake_opened_from_the_palette_takes_the_keyboard_unless_the_user_moves_focus() {
    let search = "garden.search.field";
    for moves_focus in [false, true] {
        let agent = Session {
            seed_id: Some("s-cont11".into()),
            ..session("s1", "Agent a")
        };
        let mut world = on_desktop(Vec::new(), "a", vec![agent]);
        world.daemon.on("get_command_usage", |r: &Request| {
            super::super::palette::history(r, Vec::new())
        });
        world.daemon.on("record_command_usage", |r: &Request| {
            json!({
                "event": "record_command_usage_result",
                "request_id": r["request_id"],
                "success": true,
            })
        });
        let focus_search = |world: &mut World| {
            world.gesture(|app| app.click(Target::key(search)));
            assert_eq!(focused(world).and_then(|n| n.key).as_deref(), Some(search));
        };
        if moves_focus {
            key(&mut world, Key::Escape);
        } else {
            focus_search(&mut world);
        }
        world.gesture(|app| {
            app.key(super::super::sidebar::chord(Action::UiCommandPalette));
            app.type_text("stake");
        });
        key(&mut world, Key::Enter);
        let opened = world.daemon.sent_of("open_seed");
        assert_eq!(opened.len(), 1);

        if moves_focus {
            world.gesture(|app| app.key(board()));
            focus_search(&mut world);
        }
        world.daemon.emit(message(ProfileArrangementChangedMessage {
            profile: profile(),
            desktops: vec![Desktop {
                revision: 2,
                ..desktop(vec![seed_tile("s1")], "tile-seed")
            }],
            ..ProfileArrangementChangedMessage::new()
        }));
        world.daemon.reply_to(
            &opened[0],
            OpenSeedResultMessage {
                request_id: opened[0]["request_id"].as_str().map(str::to_owned),
                success: true,
                seed_id: "s-cont11".into(),
                desktop_id: Some(DESKTOP.into()),
                tile_id: Some("tile-seed".into()),
                ..OpenSeedResultMessage::new()
            },
        );
        world.settle();

        let shown = world.daemon.sent_of("desktop_show_leaf");
        assert_eq!(shown.last().unwrap()["leaf_id"], "tile-seed");
        let window = world.automate("state", json!({"of": "window"})).unwrap();
        if moves_focus {
            assert_eq!(focused(&world).and_then(|n| n.key).as_deref(), Some(search));
            assert_eq!(window["keyboard"]["pane"], "a");
        } else {
            assert_eq!(window["keyboard"]["pane"], "tile-seed");
        }
        assert!(sleeps_once_its_timers_run(&mut world));
    }
}

#[test]
fn opening_a_seed_as_a_tile_from_home_shows_the_desktop_it_lands_on() {
    let world_daemon = Daemon::scripted().state(InitialStateMessage {
        profiles: Some(vec![profile()]),
        desktops: Some(vec![desktop(Vec::new(), "a")]),
        ..initial(vec![continued(resumable())], vec![session("s1", "Agent a")])
    });
    let known = continued(resumable());
    world_daemon.on("seed_document_get", move |r: &Request| {
        document_reply(r, Some(known.clone()))
    });
    let docked = desktop(vec![seed_tile("s1")], "a");
    world_daemon.on("open_seed", move |r: &Request| {
        vec![
            message(OpenSeedResultMessage {
                request_id: r["request_id"].as_str().map(str::to_owned),
                success: true,
                seed_id: "s-cont11".into(),
                desktop_id: Some(DESKTOP.into()),
                tile_id: Some("tile-seed".into()),
                ..OpenSeedResultMessage::new()
            }),
            message(ProfileArrangementChangedMessage {
                profile: profile(),
                desktops: vec![Desktop {
                    revision: 2,
                    ..docked.clone()
                }],
                ..ProfileArrangementChangedMessage::new()
            }),
        ]
    });
    let mut world = World::start_sized(world_daemon, (1248.0, 800.0));
    world.gesture(|app| app.key(board()));
    open_row(&mut world, "Cache store migration");

    click(&mut world, "Open as tile");

    let window = world.automate("state", json!({"of": "window"})).unwrap();
    assert_eq!(window["view"], "Desktop");
    assert_eq!(window["keyboard"]["pane"], "tile-seed");
    let leaves = world.daemon.sent_of("desktop_show_leaf");
    assert_eq!(leaves.last().unwrap()["leaf_id"], "tile-seed");
    assert!(sleeps_once_its_timers_run(&mut world));
}

#[test]
fn opens_a_seed_from_a_session_bound_seed_tile_beside_the_session_that_tile_is_bound_to() {
    let mut world = on_desktop(
        vec![seed_tile("tender")],
        "tile-seed",
        vec![session("s1", "Agent a"), session("tender", "Tender")],
    );
    world.daemon.on("open_seed", |_: &Request| ());

    click(&mut world, "Open as tile");

    let opened = world.daemon.sent_of("open_seed");
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["session_id"], "tender");
}

#[test]
fn offers_resume_of_an_outpost_session_and_reads_the_seed_again_when_the_outposts_reach_changes_during_a_read()
 {
    let on_studio = |continuation: SeedContinuation| {
        continued(SeedContinuation {
            outpost: Some("studio".into()),
            handover_placement: "placement_required".into(),
            ..continuation
        })
    };
    let reason = "outpost \"studio\" is unreachable; Resume returns when it is back";
    let unreachable = on_studio(SeedContinuation {
        directory_state: "unreachable".into(),
        resume_available: false,
        resume_reason: Some(reason.into()),
        ..resumable()
    });
    let world_daemon = daemon(vec![continued(resumable())], Vec::new());
    let document = std::sync::Arc::new(std::sync::Mutex::new(unreachable.clone()));
    let read = document.clone();
    world_daemon.on("seed_document_get", move |r: &Request| {
        document_reply(r, Some(read.lock().unwrap().clone()))
    });
    world_daemon.on("seed_resume", resume_reply(None));
    let mut world = open_garden_with(world_daemon);
    open_row(&mut world, "Cache store migration");

    let resume = world
        .screen()
        .get(Target::role("button").name("Resume on studio"));
    assert!(resume.is("disabled"), "{resume:?}");
    assert_eq!(resume.description.as_deref(), Some(reason));
    let resume_key = resume.key.clone();
    for _ in 0..12 {
        if focused(&world).and_then(|n| n.key) == resume_key {
            break;
        }
        key(&mut world, Key::Tab);
    }
    assert_eq!(focused(&world).and_then(|n| n.key), resume_key);
    click(&mut world, "Resume on studio");
    assert!(world.daemon.sent_of("seed_resume").is_empty());

    world.daemon.on("seed_document_get", |_: &Request| ());
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: PROFILE.into(),
        order: vec!["s-cont11".into()],
        seeds: Vec::new(),
        total: 1,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
    let unanswered = world
        .daemon
        .sent_of("seed_document_get")
        .pop()
        .expect("a garden change reads the open seed again");
    let sent = world.daemon.sent_of("seed_document_get").len();
    *document.lock().unwrap() = on_studio(SeedContinuation {
        directory_state: "unchecked".into(),
        ..resumable()
    });
    world.daemon.emit(OutpostsUpdatedMessage {
        outposts: vec![OutpostInfo {
            id: "studio-id".into(),
            name: "studio".into(),
            destination: "studio:2200".into(),
            state: "connected".into(),
            reach: "reachable".into(),
            state_since: "2026-10-27T10:00:00Z".into(),
            ..OutpostInfo::default()
        }],
        ..OutpostsUpdatedMessage::new()
    });
    world.settle();
    assert_eq!(world.daemon.sent_of("seed_document_get").len(), sent);
    let reread = document.clone();
    world.daemon.on("seed_document_get", move |r: &Request| {
        document_reply(r, Some(reread.lock().unwrap().clone()))
    });
    world
        .daemon
        .reply_to(&unanswered, document_reply(&unanswered, Some(unreachable)));
    world.settle();

    let returned = world
        .screen()
        .get(Target::role("button").name("Resume on studio"));
    assert!(!returned.is("disabled"), "{returned:?}");
    assert_eq!(focused(&world).and_then(|n| n.key), resume_key);
    assert!(!shows(&world, "is unreachable"));
    click(&mut world, "Resume on studio");
    let resumed = world.daemon.sent_of("seed_resume");
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0]["seed_id"], "s-cont11");
}
