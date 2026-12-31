use std::time::Duration;

use attn_protocol::{
    Desktop, DesktopPane, GardenSeedsUpdatedMessage, OutpostInfo, PartyView,
    ProfileArrangementChangedMessage, ProfileID,
};
use attn_term::{FONT_SIZE, Metrics};
use attn_testkit::{Request, Target, World, message, tree};
use serde_json::json;

use super::*;

const DESKTOP: &str = "work/desktop_1";
const KNOWN: &str = "s-7k3f9m";
const OTHER: &str = "s-2m8q4v";

fn navigable() -> Seed {
    with(seed(KNOWN, "Make seed IDs navigable"), |s| {
        s.body = "Recognize **valid** ids and [preview](https://example.test) them.".into();
        s.status = "growing".into();
        s.tender = Some(PartyView {
            name: "Trellis".into(),
            r#ref: attn_protocol::PartyRef::new("member:trellis"),
            session_id: None,
        });
    })
}

fn agent_pane(pane: &str, session: &str) -> DesktopPane {
    DesktopPane {
        desktop_id: DESKTOP.into(),
        pane_id: pane.into(),
        runtime_id: attn_protocol::TerminalID::new(format!("r-{pane}")),
        session_id: attn_protocol::SessionID::new(session),
        kind: attn_protocol::LayoutPaneKind::Agent,
        ..DesktopPane::default()
    }
}

fn desktop(tree_json: String) -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: ProfileID::new(PROFILE),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json,
        active_pane_id: "a".into(),
        panes: vec![agent_pane("a", "s1")],
        revision: 1,
        ..Desktop::default()
    }
}

/// Agent `s1`'s terminal alone on the desktop, beside `others` sessions, over a garden of
/// `seeds`.
fn start(seeds: Vec<Seed>, others: Vec<Session>, outposts: Vec<OutpostInfo>) -> World {
    let mut sessions = vec![session("s1", "Agent a")];
    sessions.extend(others);
    let daemon = Daemon::scripted().state(InitialStateMessage {
        profiles: Some(vec![Profile {
            id: ProfileID::new(PROFILE),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        }]),
        desktops: Some(vec![desktop(tree::pane("a").to_string())]),
        outposts: Some(outposts),
        ..initial(seeds, sessions)
    });
    let mut world = World::start_sized(daemon, (1400.0, 900.0));
    world.open_desktop();
    world
}

fn writing() -> World {
    start(
        vec![navigable(), seed(OTHER, "Another seed")],
        vec![],
        vec![],
    )
}

fn write(world: &mut World, seq: u32, data: &str) {
    write_to(world, "r-a", seq, data);
}

fn write_to(world: &mut World, runtime: &str, seq: u32, data: &str) {
    let mut frame = vec![0x01, runtime.len() as u8];
    frame.extend_from_slice(runtime.as_bytes());
    frame.extend_from_slice(&seq.to_be_bytes());
    frame.extend_from_slice(data.as_bytes());
    world.daemon.emit_frame(frame);
    world.settle();
}

fn cols(world: &mut World) -> usize {
    usize::from(world.terminal_size("r-a").0)
}

/// Each marked seed id's underline, as its row and columns on screen.
fn marks(world: &mut World) -> Vec<(u64, [u64; 2])> {
    marks_in(world, "r-a")
}

fn marks_in(world: &mut World, runtime: &str) -> Vec<(u64, [u64; 2])> {
    world.terminal_view(runtime).expect("the terminal is drawn")["overlays"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["kind"] == "Underline")
        .map(|o| {
            let cols = o["cols"].as_array().unwrap();
            (
                o["row"].as_u64().unwrap(),
                [cols[0].as_u64().unwrap(), cols[1].as_u64().unwrap()],
            )
        })
        .collect()
}

fn cell(world: &World, col: u16, row: u16) -> (f32, f32) {
    let (rect, _) = world
        .runtime()
        .presented("terminal.r-a")
        .expect("r-a is drawn");
    let metrics = Metrics::of(FONT_SIZE);
    (
        rect[0] + (f32::from(col) + 0.5) * metrics.cell_w,
        rect[1] + (f32::from(row) + 0.5) * metrics.cell_h,
    )
}

fn rest_on(world: &mut World, col: u16, row: u16) {
    let at = cell(world, col, row);
    world.gesture(|app| app.runtime.pointer_move(at.0, at.1));
    world.advance(Duration::from_millis(200));
}

const CARD: &str = "terminal.r-a.seed-card";

fn card(world: &World) -> Option<attn_testkit::Node> {
    world.screen().find(Target::key(CARD))
}

fn card_says(world: &World) -> Vec<(String, String)> {
    world
        .screen()
        .descendants(Target::key(CARD))
        .into_iter()
        .filter_map(|n| Some((n.role, n.name?)))
        .collect()
}

fn card_heading(world: &World) -> String {
    card_says(world)
        .into_iter()
        .find(|(role, _)| role == "heading")
        .map(|(_, name)| name)
        .expect("the seed card is open")
}

#[test]
fn marks_the_seed_ids_the_garden_knows_as_whole_words_on_every_row_a_wrapped_one_spans() {
    let mut world = start(vec![navigable()], vec![], vec![]);
    let pad = " ".repeat(cols(&mut world) - 4);
    write(
        &mut world,
        1,
        &format!(
            "known {KNOWN}; unknown {OTHER}; x{KNOWN} {KNOWN}x e\u{301}{KNOWN}\r\n{pad}{KNOWN}"
        ),
    );
    let last = cols(&mut world) as u64;
    assert_eq!(
        marks(&mut world),
        [
            (0, [6, 14]),
            (0, [55, 63]),
            (1, [last - 4, last]),
            (2, [0, 4])
        ],
        "a known id is marked, one the garden does not know or glued to a word is not, and a combining mark ends the word before it"
    );

    world.daemon.emit(message(GardenSeedsUpdatedMessage {
        profile_id: ProfileID::new(PROFILE),
        seeds: vec![navigable(), seed(OTHER, "Another seed")],
        total: 2,
        ..GardenSeedsUpdatedMessage::new()
    }));
    world.settle();
    assert!(
        marks(&mut world).contains(&(0, [24, 32])),
        "an id the garden learns about is marked"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn follows_the_ids_a_writing_terminal_scrolls_into_and_out_of_view_and_hover_opens_the_one_under_the_pointer()
 {
    let mut world = writing();
    let rows = u64::from(world.terminal_size("r-a").1);
    write(&mut world, 1, &format!("first {KNOWN}\r\n"));
    assert_eq!(marks(&mut world), [(0, [6, 14])]);

    write(
        &mut world,
        2,
        &format!("{}second {OTHER}\r\n", "\r\n".repeat(10)),
    );
    assert_eq!(marks(&mut world), [(0, [6, 14]), (11, [7, 15])]);

    write(&mut world, 3, &"\r\n".repeat(rows as usize - 4));
    assert_eq!(
        marks(&mut world),
        [(2, [7, 15])],
        "the first id scrolled out of view"
    );

    write(&mut world, 4, &"\r\n".repeat(rows as usize));
    assert_eq!(marks(&mut world), []);

    write(&mut world, 5, &format!("third {KNOWN}"));
    let bottom = rows - 1;
    assert_eq!(marks(&mut world), [(bottom, [6, 14])]);

    rest_on(&mut world, 8, bottom as u16);
    assert_eq!(card_heading(&world), "Make seed IDs navigable");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn previews_a_marked_seed_on_hover_and_opens_it_for_the_session() {
    let mut world = start(vec![navigable()], vec![], vec![]);
    write(&mut world, 1, &format!("known {KNOWN}"));

    let at = cell(&world, 8, 0);
    world.gesture(|app| app.runtime.pointer_move(at.0, at.1));
    world.advance(Duration::from_millis(100));
    assert!(
        card(&world).is_none(),
        "the card waits for the pointer to rest"
    );
    world.advance(Duration::from_millis(100));
    assert_eq!(card_heading(&world), "Make seed IDs navigable");
    let shown: Vec<String> = card_says(&world)
        .into_iter()
        .map(|(_, name)| name)
        .collect();
    assert!(
        shown
            .iter()
            .any(|t| t == "Recognize valid ids and preview them."),
        "{shown:?}"
    );
    assert!(shown.iter().any(|t| t == "Trellis"), "{shown:?}");
    assert_eq!(
        marks(&mut world),
        [(0, [6, 14])],
        "the previewed id stays marked"
    );

    world.gesture(|app| app.click(Target::key(format!("{CARD}.open"))));
    let sent = world.daemon.sent_of("open_seed");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["seed_id"], KNOWN);
    assert_eq!(sent[0]["session_id"], "s1");
    assert!(card(&world).is_none());
    world.advance(Duration::from_millis(250));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_profile_switch_stops_marking_the_seed_ids_of_the_profile_left_behind() {
    let mut world = start(vec![navigable()], vec![], vec![]);
    write(&mut world, 1, &format!("known {KNOWN}"));
    rest_on(&mut world, 8, 0);
    assert!(card(&world).is_some());

    let side = Profile {
        id: ProfileID::new("side"),
        name: "Side".into(),
        current_desktop_id: "side/desktop_1".into(),
        ..Profile::default()
    };
    world
        .daemon
        .emit(message(attn_protocol::ProfilesChangedMessage {
            profiles: vec![
                Profile {
                    id: ProfileID::new(PROFILE),
                    name: "Work".into(),
                    ..Profile::default()
                },
                side.clone(),
            ],
            ..attn_protocol::ProfilesChangedMessage::new()
        }));
    world.daemon.emit(message(ProfileArrangementChangedMessage {
        profile: side,
        desktops: vec![Desktop {
            id: "side/desktop_1".into(),
            profile_id: ProfileID::new("side"),
            name: "Desktop 1".into(),
            order_key: "1".into(),
            tree_json: tree::pane("b").to_string(),
            active_pane_id: "b".into(),
            panes: vec![DesktopPane {
                desktop_id: "side/desktop_1".into(),
                ..agent_pane("b", "s9")
            }],
            revision: 1,
            ..Desktop::default()
        }],
        ..ProfileArrangementChangedMessage::new()
    }));
    world.settle();
    write_to(&mut world, "r-b", 1, &format!("known {KNOWN}"));

    assert!(card(&world).is_none());
    assert_eq!(marks_in(&mut world, "r-b"), []);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn resolves_archived_closed_seeds_on_demand_for_terminal_marks_hover_card_and_profile_switch() {
    let archived_id = "s-arc901";
    let missing_id = "s-zzz999";
    let archived = with(
        closed(seed(archived_id, "Archived migration"), "harvested"),
        |s| {
            s.body = "Moved closed seeds off the live broadcast.".into();
        },
    );
    let mut world = start(vec![seed(OTHER, "Open seed")], vec![], vec![]);
    let archived_reply = archived.clone();
    world.daemon.on("garden_seeds_lookup", move |r: &Request| {
        let ids: Vec<&str> = r["ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
            .collect();
        let seeds = if ids.contains(&archived_id) {
            vec![archived_reply.clone()]
        } else {
            Vec::new()
        };
        message(attn_protocol::GardenSeedsLookupResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            seeds,
            ..attn_protocol::GardenSeedsLookupResultMessage::new()
        })
    });

    write(
        &mut world,
        1,
        &format!("done {archived_id} nope {missing_id}"),
    );
    let lookups = world.daemon.sent_of("garden_seeds_lookup");
    assert_eq!(lookups.len(), 1);
    assert_eq!(lookups[0]["ids"], json!([archived_id, missing_id]));
    assert_eq!(marks(&mut world), [(0, [5, 13])]);

    rest_on(&mut world, 7, 0);
    assert_eq!(card_heading(&world), "Archived migration");
    assert!(
        world
            .screen()
            .find(Target::key(format!("{CARD}.excerpt")))
            .and_then(|n| n.name)
            .is_some_and(|text| text.contains("Moved closed seeds off the live broadcast."))
    );

    write(&mut world, 2, &format!("\r\nagain {missing_id}"));
    assert_eq!(
        world.daemon.sent_of("garden_seeds_lookup").len(),
        1,
        "unknown seed id must not be queried again"
    );

    let side = Profile {
        id: ProfileID::new("side"),
        name: "Side".into(),
        current_desktop_id: "side/desktop_1".into(),
        ..Profile::default()
    };
    world
        .daemon
        .emit(message(attn_protocol::ProfilesChangedMessage {
            profiles: vec![
                Profile {
                    id: ProfileID::new(PROFILE),
                    name: "Work".into(),
                    ..Profile::default()
                },
                side.clone(),
            ],
            ..attn_protocol::ProfilesChangedMessage::new()
        }));
    world.daemon.emit(message(ProfileArrangementChangedMessage {
        profile: side,
        desktops: vec![Desktop {
            id: "side/desktop_1".into(),
            profile_id: ProfileID::new("side"),
            name: "Desktop 1".into(),
            order_key: "1".into(),
            tree_json: tree::pane("b").to_string(),
            active_pane_id: "b".into(),
            panes: vec![DesktopPane {
                desktop_id: "side/desktop_1".into(),
                ..agent_pane("b", "s9")
            }],
            revision: 1,
            ..Desktop::default()
        }],
        ..ProfileArrangementChangedMessage::new()
    }));
    world.daemon.on("garden_seeds_lookup", |r: &Request| {
        message(attn_protocol::GardenSeedsLookupResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            seeds: Vec::new(),
            ..attn_protocol::GardenSeedsLookupResultMessage::new()
        })
    });
    world.settle();
    write_to(&mut world, "r-b", 1, &format!("done {archived_id}"));
    assert_eq!(marks_in(&mut world, "r-b"), []);
    assert!(world.runtime_is_at_rest());
}
