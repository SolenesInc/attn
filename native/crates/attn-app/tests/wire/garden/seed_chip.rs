use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    CommandUsage, Desktop, DesktopPane, GetCommandUsageResultMessage, PartyView, ProfileID,
    RecordCommandUsageResultMessage, SeedPlotProgress, SessionStateChangedMessage,
};
use attn_testkit::tree::pane;
use attn_testkit::{Request, Target, World, key_event};

use super::*;

const DESKTOP: &str = "work/desktop_1";

fn tended_by(seed: Seed, session: &str) -> Seed {
    with(seed, |s| {
        s.status = "growing".into();
        s.claimed = true;
        s.tender = Some(PartyView {
            name: "Builder".into(),
            r#ref: attn_protocol::PartyRef::new(format!("session:{session}")),
            session_id: Some(attn_protocol::SessionID::new(session)),
        });
    })
}

fn claimed_for(seed: Seed, member: &str, session: Option<&str>) -> Seed {
    with(seed, |s| {
        s.status = "growing".into();
        s.claimed = true;
        s.tender = Some(PartyView {
            name: member.into(),
            r#ref: attn_protocol::PartyRef::new(format!("member:{member}")),
            session_id: session.map(attn_protocol::SessionID::new),
        });
    })
}

fn agent(seed_id: Option<&str>) -> Session {
    Session {
        seed_id: seed_id.map(str::to_owned),
        ..session("s1", "Agent a")
    }
}

fn desktop() -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: ProfileID::new(PROFILE),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: pane("a").to_string(),
        active_pane_id: "a".into(),
        panes: vec![DesktopPane {
            desktop_id: DESKTOP.into(),
            pane_id: "a".into(),
            runtime_id: attn_protocol::TerminalID::new("r-a"),
            session_id: attn_protocol::SessionID::new("s1"),
            kind: attn_protocol::LayoutPaneKind::Agent,
            ..DesktopPane::default()
        }],
        revision: 1,
        ..Desktop::default()
    }
}

/// The agent `session` alone on a desktop, over a garden of `seeds`, with a daemon that leaves
/// seed reads for the test to answer.
fn start(seeds: Vec<Seed>, session: Session) -> World {
    let daemon = Daemon::scripted().state(InitialStateMessage {
        profiles: Some(vec![Profile {
            id: ProfileID::new(PROFILE),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        }]),
        desktops: Some(vec![desktop()]),
        ..initial(seeds, vec![session])
    });
    daemon
        .on("get_command_usage", |r| {
            message(GetCommandUsageResultMessage {
                request_id: r["request_id"].as_str().unwrap().into(),
                profile_id: ProfileID::new(r["profile_id"].as_str().unwrap()),
                success: true,
                entries: Vec::<CommandUsage>::new(),
                ..GetCommandUsageResultMessage::new()
            })
        })
        .on("record_command_usage", |r| {
            message(RecordCommandUsageResultMessage {
                request_id: r["request_id"].as_str().unwrap().into(),
                success: true,
                ..RecordCommandUsageResultMessage::new()
            })
        });
    let mut world = World::start_sized(daemon, (1400.0, 900.0));
    world.open_desktop();
    world
}

fn chip(world: &World) -> Option<String> {
    world.screen().find(Target::key("tile.a.seed"))?.name
}

fn opened(world: &World) -> Vec<(String, String)> {
    world
        .daemon
        .sent_of("open_seed")
        .iter()
        .map(|r| {
            (
                r["seed_id"].as_str().unwrap_or_default().to_owned(),
                r["session_id"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

fn listed(world: &World) -> Option<Vec<String>> {
    world
        .screen()
        .find(Target::role("list-box").name("Seeds this agent is tending"))?;
    Some(
        world
            .screen()
            .all(Target::role("list-box-option"))
            .into_iter()
            .filter_map(|n| n.name)
            .collect(),
    )
}

fn context(world: &World) -> Option<Vec<String>> {
    world
        .screen()
        .find(Target::role("dialog").name("Seed context"))?;
    Some(
        world
            .screen()
            .descendants(Target::key("tile.a.seed.popover"))
            .into_iter()
            .filter_map(|n| n.name)
            .collect(),
    )
}

fn says(world: &World, words: &str) -> bool {
    context(world).is_some_and(|said| said.iter().any(|w| w == words))
}

fn show_seeds(world: &mut World) {
    let ev = match Keymap::from_setting(None, attn_testkit::platform())
        .binding(&Action::UiCommandPalette)
    {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("the command palette has no single chord: {other:?}"),
    };
    world.gesture(|app| app.key(ev));
    world.gesture(|app| app.type_text("Show Agent a's seeds"));
    key(world, Key::Enter);
}

fn key(world: &mut World, key: Key) {
    world.gesture(|app| {
        app.key(KeyEvent {
            key,
            mods: Mods::default(),
        })
    });
}

fn note(id: &str, kind: &str, body: &str, at: &str) -> SeedNote {
    SeedNote {
        id: id.into(),
        kind: kind.into(),
        body: body.into(),
        created_at: at.into(),
        author: ActorView {
            name: "the user".into(),
            r#ref: attn_protocol::ActorRef::new("user"),
        },
        ..SeedNote::default()
    }
}

fn answer(world: &mut World, request: &Request, seed: Seed, notes: Vec<SeedNote>) {
    world.daemon.reply_to(
        request,
        SeedDocumentGetResultMessage {
            request_id: request["request_id"].as_str().unwrap().into(),
            success: true,
            document: Some(SeedDocument {
                notes_total: notes.len() as i64,
                notes,
                seed,
                ..SeedDocument::default()
            }),
            ..SeedDocumentGetResultMessage::new()
        },
    );
    world.settle();
}

fn reads(world: &World) -> Vec<Request> {
    world.daemon.sent_of("seed_document_get")
}

#[test]
fn an_agent_that_reports_to_a_seed_the_garden_does_not_hold_names_it_by_id_opens_it_and_drops_it_when_it_stops()
 {
    let mut world = start(Vec::new(), agent(Some("s-late11")));
    assert_eq!(
        chip(&world).as_deref(),
        Some("s-late11, Unknown. Open seed")
    );
    world.gesture(|app| app.click(Target::key("tile.a.seed")));
    assert_eq!(opened(&world), [("s-late11".into(), "s1".into())]);

    world.daemon.emit(SessionStateChangedMessage {
        session: agent(None),
        ..SessionStateChangedMessage::new()
    });
    world.settle();
    assert_eq!(chip(&world), None);
    assert!(sleeps_once_its_timers_run(&mut world));
}

#[test]
fn a_plot_chip_counts_its_seeds_and_a_press_pins_their_list_until_a_second_press() {
    let mut world = start(
        vec![
            with(seed("s-plot11", "the arc"), |s| {
                s.plot_progress = Some(SeedPlotProgress {
                    done: 2,
                    total: 5,
                    ready: 1,
                    growing: 1,
                    blocked: 1,
                    ..SeedPlotProgress::default()
                })
            }),
            tended_by(part_of("s-plot11", "s-a", "first step"), "s1"),
            tended_by(part_of("s-plot11", "s-b", "second step"), "s1"),
        ],
        agent(None),
    );
    assert_eq!(
        chip(&world).as_deref(),
        Some("the arc, 2/5 harvested. Show seeds")
    );

    world.gesture(|app| app.click(Target::key("tile.a.seed")));
    assert_eq!(
        listed(&world).expect("a press pins the list"),
        [
            "the arc · 2/5",
            "first step · Growing",
            "second step · Growing"
        ]
    );
    let [cx, _, cw, _] = world.rect("tile.a.seed");
    let [px, _, pw, _] = world.rect("tile.a.seed.popover");
    assert_eq!(
        px + pw,
        cx + cw,
        "the list hangs from the chip's right end, reaching left"
    );
    let [x, y, w, h] = world
        .runtime()
        .presented("tile.a.seed")
        .expect("the chip is drawn")
        .0;
    world.gesture(|app| app.click_at((x + w / 2.0, y + h / 2.0)));
    assert_eq!(listed(&world), None);
    assert!(opened(&world).is_empty());
    assert!(sleeps_once_its_timers_run(&mut world));
}

#[test]
fn with_vim_keys_on_j_and_k_walk_a_pinned_seed_list_and_with_them_off_they_do_nothing() {
    for vim in [true, false] {
        let mut world = start(
            vec![
                seed("s-plot11", "the arc"),
                tended_by(part_of("s-plot11", "s-a", "first step"), "s1"),
                tended_by(part_of("s-plot11", "s-b", "second step"), "s1"),
            ],
            agent(None),
        );
        let mut settings = std::collections::BTreeMap::new();
        settings.insert("vim_mode_enabled".into(), vim.to_string());
        world.daemon.emit(attn_protocol::SettingsUpdatedMessage {
            settings: Some(settings),
            ..attn_protocol::SettingsUpdatedMessage::new()
        });
        world.settle();
        world.gesture(|app| app.click(Target::key("tile.a.seed")));
        for letter in ["j", "j", "k"] {
            key(&mut world, Key::Text(letter.into()));
        }
        key(&mut world, Key::Enter);
        let lands = if vim { "s-a" } else { "s-plot11" };
        assert_eq!(
            opened(&world).first().map(|(seed, _)| seed.as_str()),
            Some(lands),
            "vim {vim}"
        );
    }
}

#[test]
fn the_chip_counts_only_seeds_tended_in_this_session_by_it_or_its_crew_member_and_finds_their_plot_even_through_a_cycle()
 {
    let cases = [
        (
            vec![
                tended_by(seed("s-mine", "Session work"), "s1"),
                tended_by(seed("s-other", "Other work"), "s-oak"),
                with(seed("s-idle", "Member work"), |s| {
                    s.tender = Some(PartyView {
                        name: "fern".into(),
                        r#ref: attn_protocol::PartyRef::new("member:fern"),
                        session_id: None,
                    })
                }),
            ],
            "Session work, Growing. Open seed",
        ),
        (
            vec![
                claimed_for(seed("s-member", "Member work"), "fern", Some("s1")),
                tended_by(seed("s-session", "Session work"), "s1"),
                claimed_for(seed("s-oak", "Other work"), "oak", Some("s-oak")),
            ],
            "tending 2, Growing. Show seeds",
        ),
        (
            vec![
                claimed_for(seed("s-member", "Member work"), "fern", Some("s1")),
                tended_by(seed("s-oldday", "Old day work"), "sess-old"),
            ],
            "Member work, Growing. Open seed",
        ),
        (
            vec![
                tended_by(seed("s-plot11", "the arc"), "s1"),
                tended_by(part_of("s-plot11", "s-a", "a"), "s1"),
            ],
            "the arc, Growing. Show seeds",
        ),
        (
            vec![
                tended_by(part_of("s-b", "s-a", "a"), "s1"),
                tended_by(part_of("s-a", "s-b", "b"), "s1"),
            ],
            "a, Growing. Show seeds",
        ),
    ];
    for (seeds, name) in cases {
        let world = start(seeds, agent(None));
        assert_eq!(chip(&world).as_deref(), Some(name));
        assert!(world.runtime_is_at_rest());
    }
}

#[test]
fn the_seed_context_reads_its_latest_note_only_while_open_and_leaves_out_activity() {
    let done = with(seed("s-work11", "Garden icons"), |s| {
        s.status = "harvested".into();
        s.reason = Some("All five states are legible.".into());
    });
    let mut world = start(vec![done.clone()], agent(Some("s-work11")));
    assert!(reads(&world).is_empty());

    show_seeds(&mut world);
    let read = reads(&world)
        .pop()
        .expect("the open popover reads its seed");
    assert!(says(&world, "Loading latest note…"));
    answer(
        &mut world,
        &read,
        done,
        vec![
            note(
                "n-1",
                "note",
                "Leaves look good at **header** size.",
                "2026-11-13T09:00:00Z",
            ),
            note(
                "n-2",
                "attach",
                "attached screenshot",
                "2099-01-01T00:00:00Z",
            ),
            note(
                "n-3",
                "move",
                "harvested: All five states are legible.",
                "2099-01-01T00:00:01Z",
            ),
            note("n-4", "link", "now blocks s-next11", "2099-01-01T00:00:02Z"),
        ],
    );
    assert!(says(&world, "Leaves look good at header size."));
    assert!(says(&world, "Outcome"));
    assert!(says(&world, "All five states are legible."));
    assert!(!says(&world, "attached screenshot"));
    assert!(!says(&world, "now blocks s-next11"));
    assert_eq!(reads(&world).len(), 1);

    key(&mut world, Key::Escape);
    assert_eq!(context(&world), None);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_open_context_reads_a_garden_push_heard_during_a_read_that_failed() {
    let value = tended_by(seed("s-work11", "Garden icons"), "s1");
    let mut world = start(vec![value.clone()], agent(None));
    show_seeds(&mut world);
    let early = reads(&world)
        .pop()
        .expect("the open popover reads its seed");
    let sent = reads(&world).len();

    let revised = with(value.clone(), |s| s.rev = 2);
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: ProfileID::new(PROFILE),
        order: vec![value.id.clone()],
        seeds: Vec::new(),
        total: 1,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
    assert_eq!(reads(&world).len(), sent);
    world.daemon.reply_to(
        &early,
        SeedDocumentGetResultMessage {
            request_id: early["request_id"].as_str().unwrap().into(),
            success: false,
            error: Some("offline".into()),
            ..SeedDocumentGetResultMessage::new()
        },
    );
    world.settle();
    let late = reads(&world)
        .pop()
        .expect("a garden change that carries no seed, as a new note's, reads it again");
    assert_ne!(late["request_id"], early["request_id"]);
    answer(
        &mut world,
        &late,
        revised,
        vec![note(
            "n-2",
            "note",
            "Finished and verified.",
            "2026-11-13T10:00:00Z",
        )],
    );
    assert!(says(&world, "Finished and verified."));
    assert!(!says(&world, "Latest note unavailable."));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_open_agents_closed_seed_shows_its_title_and_state_and_sends_no_read_at_each_garden_push() {
    let growing = tended_by(seed("s-tap11", "Tap letter draft"), "s1");
    let mut world = start(vec![growing], agent(Some("s-tap11")));
    assert_eq!(
        chip(&world).as_deref(),
        Some("Tap letter draft, Growing. Open seed")
    );
    assert!(reads(&world).is_empty());

    let harvested = with(seed("s-tap11", "Tap letter draft"), |s| {
        s.status = "harvested".into();
        s.reason = Some("Drafted letter.".into());
        s.rev = 2;
    });
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: ProfileID::new(PROFILE),
        order: vec![harvested.id.clone()],
        seeds: vec![harvested.clone()],
        total: 1,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
    assert_eq!(
        chip(&world).as_deref(),
        Some("Tap letter draft, Harvested. Open seed")
    );
    assert!(reads(&world).is_empty());

    let other = seed("s-other1", "Unrelated task");
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: ProfileID::new(PROFILE),
        order: vec![other.id.clone(), harvested.id.clone()],
        seeds: vec![other.clone()],
        total: 2,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
    assert_eq!(
        chip(&world).as_deref(),
        Some("Tap letter draft, Harvested. Open seed")
    );
    assert!(
        reads(&world).is_empty(),
        "an idle tile with a harvested seed sends no read at each garden push"
    );

    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: ProfileID::new(PROFILE),
        order: vec![other.id.clone()],
        seeds: Vec::new(),
        total: 2,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
    assert_eq!(chip(&world).as_deref(), Some("s-tap11, Unknown. Open seed"));

    let withered = with(seed("s-tap11", "Tap letter draft"), |s| {
        s.status = "withered".into();
        s.reason = Some("No longer needed.".into());
        s.rev = 3;
    });
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: ProfileID::new(PROFILE),
        order: vec![other.id.clone(), withered.id.clone()],
        seeds: vec![withered.clone()],
        total: 2,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
    assert_eq!(
        chip(&world).as_deref(),
        Some("Tap letter draft, Withered. Open seed")
    );
    assert!(reads(&world).is_empty());

    let another = seed("s-other2", "Another task");
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: ProfileID::new(PROFILE),
        order: vec![another.id.clone(), other.id.clone(), withered.id.clone()],
        seeds: vec![another],
        total: 3,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
    assert_eq!(
        chip(&world).as_deref(),
        Some("Tap letter draft, Withered. Open seed")
    );
    assert!(
        reads(&world).is_empty(),
        "an idle tile with a withered seed sends no read at each garden push"
    );

    let replanted = with(seed("s-tap11", "Tap letter draft"), |s| {
        s.status = "planted".into();
        s.rev = 4;
    });
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: ProfileID::new(PROFILE),
        order: vec![other.id.clone(), replanted.id.clone()],
        seeds: vec![replanted],
        total: 3,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
    assert_eq!(
        chip(&world).as_deref(),
        Some("Tap letter draft, Planted. Open seed")
    );
    assert!(reads(&world).is_empty());
    assert!(world.runtime_is_at_rest());
}
