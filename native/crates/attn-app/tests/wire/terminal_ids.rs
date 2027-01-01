use std::time::Duration;

use attn_protocol::{
    Ask, Desktop, DesktopPane, GardenSeedsChangedMessage, OpenSeedResultMessage, Profile,
    ProfileArrangementChangedMessage, ProfileID, ProfilesChangedMessage,
    ResolveSessionsResultMessage, ResolvedSession, ResolvedSlug, Seed, Session,
    SessionClosedMessage, SessionDelegationRole, SessionLedgerEntry, SessionReopen,
    SessionReopenResult, SessionReopenResultMessage, SessionStateChangedMessage,
    SessionUnregisteredMessage,
};
use attn_testkit::{Driver, Node, Request, Target, World, message, tree};
use rune::{Cursor, Key, KeyEvent, Mods, PhysicalInput};
use serde_json::{Value, json};

use super::ledger::{closed, entry, hold, ledger_daemon, query_text, refuse_with, rows};
use super::terminal::{cell, desktop, inputs, output, pane, profile, showing};
use crate::wire::mac;

pub(super) const BUILDER: &str = "3f9a2c4e-8b1d-4c6e-9a7f-2d5e8c1b4a6f";
pub(super) const BUILDER_SHORT: &str = "ag-7yd2rk";
pub(super) const MAPPER: &str = "c5e81f07-4a36-4f8f-b2d9-7701aa5c9e3d";
pub(super) const MAPPER_SHORT: &str = "ag-rqm1y1";
pub(super) const STRANGER: &str = "9d2e4f61-5b08-4c3a-87e9-f1a60d7c2b54";
pub(super) const SEED: &str = "s-7k3f9m";

pub(super) const AGENT_CARD: &str = "terminal.r1.agent-card";
pub(super) const SEED_CARD: &str = "terminal.r1.seed-card";

pub(super) fn agent(id: &str, label: &str) -> Session {
    Session {
        id: attn_protocol::SessionID::new(id),
        label: label.into(),
        agent: "claude".into(),
        state: attn_protocol::SessionState::Working,
        profile_id: ProfileID::new("work"),
        ..Session::default()
    }
}

pub(super) fn builder() -> Session {
    Session {
        delegation_role: Some(SessionDelegationRole {
            name: "Builder".into(),
            ..SessionDelegationRole::default()
        }),
        ..agent(BUILDER, "Fix the retry uploader")
    }
}

pub(super) fn mapper() -> SessionLedgerEntry {
    SessionLedgerEntry {
        branch: Some("upload-retry-map".into()),
        ..closed(entry(MAPPER, "Map where uploads retry", 180), "user")
    }
}

pub(super) fn mapped() -> Seed {
    Seed {
        profile_id: ProfileID::new("work"),
        id: SEED.into(),
        title: "Map the uploader".into(),
        status: "harvested".into(),
        last_execution_id: Some(attn_protocol::SessionID::new(MAPPER)),
        ..Seed::default()
    }
}

/// A window whose one terminal shows agent `s1`, which reads about the others.
pub(super) fn start(
    others: Vec<Session>,
    seeds: Vec<Seed>,
    ledger: Vec<SessionLedgerEntry>,
) -> World {
    let mut sessions = vec![agent("s1", "Reader")];
    sessions.extend(others);
    let reader = DesktopPane {
        session_id: attn_protocol::SessionID::new("s1"),
        ..pane("t1", "r1")
    };
    let mut state = showing(vec![reader], "daemon-1");
    state.sessions = Some(sessions);
    state.seeds_total = Some(seeds.len() as i64);
    state.seeds = Some(seeds);
    let mut world = World::start_sized(ledger_daemon(state, ledger.clone()), (1400.0, 900.0));
    resolves(&world, ledger);
    world.open_desktop();
    world
}

/// Answers the sessions the app asks about with those of `ledger` it names.
pub(super) fn resolves(world: &World, ledger: Vec<SessionLedgerEntry>) {
    world.daemon.on("resolve_sessions", move |r| {
        let found = ledger
            .iter()
            .filter(|e| {
                names(r).iter().any(|n| n == e.id.as_str())
                    || names(r).contains(&short(e.id.as_str()))
            })
            .map(|e| resolved(r, e))
            .collect();
        answer(r, found)
    });
}

fn short(id: &str) -> String {
    attn_protocol::session_id::short(id).into_owned()
}

fn names(request: &Request) -> Vec<String> {
    let refs = request["refs"].as_array().unwrap();
    refs.iter()
        .map(|r| r.as_str().unwrap().to_owned())
        .collect()
}

fn resolved(request: &Request, entry: &SessionLedgerEntry) -> ResolvedSession {
    let named = names(request)
        .into_iter()
        .find(|r| r.as_str() == entry.id.as_str() || *r == short(entry.id.as_str()));
    ResolvedSession {
        r#ref: named.unwrap(),
        closed: entry.clone(),
    }
}

fn answer(request: &Request, found: Vec<ResolvedSession>) -> Value {
    message(ResolveSessionsResultMessage {
        request_id: request["request_id"].as_str().unwrap().into(),
        success: true,
        found,
        ..ResolveSessionsResultMessage::new()
    })
}

pub(super) fn asked(world: &World) -> Vec<Vec<String>> {
    let sent = world.daemon.sent_of("resolve_sessions");
    sent.iter().map(names).collect()
}

pub(super) fn write(world: &mut World, seq: u32, text: &str) {
    output(world, seq, text.as_bytes());
    world.settle();
}

type Cells = (u64, [u64; 2]);

/// The overlays on screen, each as its kind and the row and columns it covers.
fn overlays_in(world: &mut World, runtime: &str) -> Vec<(String, Cells)> {
    let view = world.terminal_view(runtime).expect("it is drawn");
    let overlays = view["overlays"].as_array().unwrap().iter();
    overlays
        .map(|o| {
            let cols = o["cols"].as_array().unwrap();
            (
                o["kind"].as_str().unwrap().to_owned(),
                (
                    o["row"].as_u64().unwrap(),
                    [cols[0].as_u64().unwrap(), cols[1].as_u64().unwrap()],
                ),
            )
        })
        .collect()
}

/// Each marked id's underline, and the role icon before it, as its row and columns on screen.
fn marks_in(world: &mut World, runtime: &str) -> Vec<Cells> {
    let overlays = overlays_in(world, runtime);
    let icon_before = |(row, [start, _]): Cells| {
        let icon = |(kind, (r, cols)): &(String, Cells)| {
            (kind.starts_with("Sprite") && *r == row && cols[1] == start).then_some(cols[0])
        };
        overlays.iter().find_map(icon)
    };
    let underlines = overlays.iter().filter(|(kind, _)| kind == "Underline");
    underlines
        .map(|&(_, at)| (at.0, [icon_before(at).unwrap_or(at.1[0]), at.1[1]]))
        .collect()
}

fn marks(world: &mut World) -> Vec<(u64, [u64; 2])> {
    marks_in(world, "r1")
}

/// The marked words on screen, each row's part of a wrapped one on its own.
fn marked(world: &mut World) -> Vec<String> {
    let lines = world.terminal_text("r1");
    marks(world)
        .into_iter()
        .map(|(row, [start, end])| {
            let cells = lines[row as usize].chars().filter(|c| *c != '\u{301}');
            let cells = cells.skip(start as usize);
            cells.take((end - start) as usize).collect()
        })
        .collect()
}

pub(super) fn rest_on(world: &mut World, col: u16, row: u16) {
    let at = cell(world, col, row);
    world.gesture(|app| app.runtime.pointer_move(at.0, at.1));
    world.advance(Duration::from_millis(200));
}

pub(super) fn held_accelerator() -> Mods {
    Mods {
        logo: mac(),
        cmd: true,
        ctrl: !mac(),
        ..Mods::default()
    }
}

fn accelerator(world: &mut World, held: bool) {
    let mods = if held {
        held_accelerator()
    } else {
        Mods::default()
    };
    world.gesture(|app| app.runtime.physical_input(PhysicalInput::Modifiers(mods)));
}

fn opens(world: &mut World, col: u16, row: u16) {
    let at = cell(world, col, row);
    world.gesture(|app| app.runtime.pointer_move(at.0, at.1));
    accelerator(world, true);
    world.gesture(|app| {
        app.runtime.pointer_down(at.0, at.1);
        app.runtime.pointer_up(at.0, at.1);
    });
    accelerator(world, false);
}

pub(super) fn key(world: &mut World, key: Key) {
    world.gesture(|app| {
        app.key(KeyEvent {
            key,
            mods: Mods::default(),
        })
    });
}

pub(super) fn letter(world: &mut World, c: &str) {
    key(world, Key::Text(c.into()));
}

pub(super) fn into_card() -> &'static str {
    if mac() { "mod+i" } else { "mod+shift+i" }
}

pub(super) fn takes_keyboard(world: &mut World) {
    world.gesture(|app| app.press(into_card()));
}

pub(super) fn shown(world: &World, card: &str) -> bool {
    world.screen().find(Target::key(card)).is_some()
}

pub(super) fn said(world: &World, part: &str) -> Option<String> {
    let key = format!("{AGENT_CARD}.picked.{part}");
    world.screen().find(Target::key(key))?.name
}

fn buttons(world: &World, card: &str) -> Vec<String> {
    let parts: Vec<Node> = world.screen().descendants(Target::key(card));
    parts
        .into_iter()
        .filter(|n| n.role == "button")
        .filter_map(|n| n.name)
        .collect()
}

pub(super) fn sessions_shown(world: &World) -> Vec<String> {
    super::ledger::shown_session(world)
}

pub(super) fn rests(world: &mut World) {
    world.advance(Duration::from_millis(250));
    assert!(world.runtime_is_at_rest());
}

fn closes_builder(world: &mut World) {
    world.daemon.emit(message(SessionClosedMessage {
        session_ledger_entry: closed(entry(BUILDER, "Fix the retry uploader", 1), "user"),
        ..SessionClosedMessage::new()
    }));
    world.daemon.emit(message(SessionUnregisteredMessage {
        session: builder(),
        ..SessionUnregisteredMessage::new()
    }));
    world.settle();
}

#[test]
fn marks_every_form_of_a_live_sessions_id_as_a_whole_word_on_every_row_it_wraps_over() {
    let mut world = start(vec![builder()], vec![], vec![]);
    let cols = usize::from(world.terminal_size("r1").0);
    write(
        &mut world,
        1,
        &format!(
            "{BUILDER_SHORT} 3f9a2c4e {BUILDER}\r\nx{BUILDER_SHORT} {BUILDER_SHORT}x 13f9a2c4e 3f9a2c4e_ e\u{301}{BUILDER_SHORT} {BUILDER_SHORT}e\u{301}\r\ncommit 1d4e6f90 AG-7YD2RK\r\n{}{BUILDER}",
            " ".repeat(cols - 10)
        ),
    );
    assert_eq!(
        marked(&mut world),
        [
            BUILDER_SHORT,
            "3f9a2c4e",
            BUILDER,
            BUILDER_SHORT,
            &BUILDER[..10],
            &BUILDER[10..],
        ],
        "a word glued to an id leaves it unmarked, and a combining mark ends the word before it"
    );
    let cols = cols as u64;
    assert_eq!(
        marks(&mut world)[3..],
        [
            (1, [43, 52]),
            (3, [cols - 10, cols]),
            (4, [0, BUILDER.len() as u64 - 10])
        ]
    );
    assert_eq!(asked(&world), Vec::<Vec<String>>::new());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn follows_the_sessions_of_the_profile_as_they_start_and_close_and_marks_no_other_profiles() {
    let stranger = Session {
        profile_id: ProfileID::new("side"),
        ..agent(STRANGER, "Elsewhere")
    };
    let mut world = start(vec![stranger], vec![], vec![]);
    write(
        &mut world,
        1,
        &format!("{STRANGER} 9d2e4f61 ag-kmq4yr 3f9a2c4e {BUILDER_SHORT}"),
    );
    assert_eq!(marked(&mut world), Vec::<String>::new());

    world.daemon.emit(message(SessionStateChangedMessage {
        session: builder(),
        ..SessionStateChangedMessage::new()
    }));
    world.settle();
    assert_eq!(marked(&mut world), ["3f9a2c4e", BUILDER_SHORT]);

    closes_builder(&mut world);
    assert_eq!(
        marked(&mut world),
        ["3f9a2c4e", BUILDER_SHORT],
        "a session that closed stays marked"
    );
    rest_on(&mut world, 58, 0);
    assert!(said(&world, "state").is_some_and(|s| s.starts_with("closed")));
    world.daemon.emit(message(SessionStateChangedMessage {
        session: builder(),
        ..SessionStateChangedMessage::new()
    }));
    world.settle();
    assert_eq!(
        said(&world, "state").as_deref(),
        Some("working"),
        "the card of a session that came back shows it live"
    );
    rests(&mut world);
}

#[test]
fn a_short_id_two_live_sessions_share_is_not_marked_and_their_longer_ids_are() {
    let twin = "3f9a2c4d-0000-4000-8000-000000000001";
    let mut world = start(vec![builder(), agent(twin, "Twin")], vec![], vec![]);
    write(
        &mut world,
        1,
        &format!("{BUILDER_SHORT} 3f9a2c4e 3f9a2c4d {twin}"),
    );
    assert_eq!(marked(&mut world), ["3f9a2c4e", "3f9a2c4d", twin]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn asks_once_in_one_request_about_the_explicit_ids_it_does_not_know_and_marks_the_closed_ones() {
    let mut world = start(vec![builder()], vec![], vec![mapper()]);
    let unknown = "00000000-0000-4000-8000-000000000000";
    write(
        &mut world,
        1,
        &format!("{MAPPER_SHORT} {unknown} ag-zzzzzz 1d4e6f90 c5e81f07 {BUILDER_SHORT}\r\n"),
    );
    assert_eq!(asked(&world), [[unknown, MAPPER_SHORT, "ag-zzzzzz"]]);
    assert_eq!(
        marked(&mut world),
        [MAPPER_SHORT, "c5e81f07", BUILDER_SHORT],
        "once the app knows a closed session, its eight hex digits mark too"
    );

    write(&mut world, 2, &format!("{unknown} ag-zzzzzz {MAPPER}\r\n"));
    assert_eq!(asked(&world).len(), 1, "an id is asked about once");
    assert_eq!(marked(&mut world).last().unwrap(), MAPPER);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn asks_again_about_an_id_no_answer_came_for_once_the_text_changes_and_one_request_at_a_time() {
    let mut world = start(vec![], vec![], vec![mapper()]);
    let held = hold(&world, "resolve_sessions");
    write(&mut world, 1, &format!("{MAPPER_SHORT}\r\n"));
    write(&mut world, 2, "ag-zzzzzz\r\n");
    assert_eq!(asked(&world), [[MAPPER_SHORT]]);
    assert_eq!(marked(&mut world), Vec::<String>::new());

    world.daemon.on("resolve_sessions", |r| {
        let found = match names(r).contains(&MAPPER_SHORT.to_owned()) {
            true => vec![resolved(r, &mapper())],
            false => vec![],
        };
        answer(r, found)
    });
    let request = held.lock().unwrap().remove(0);
    world.daemon.reply_to(
        &request,
        json!({"event": "resolve_sessions_result", "success": false, "error": "busy", "found": []}),
    );
    world.settle();
    assert_eq!(
        asked(&world)[1..],
        [[MAPPER_SHORT, "ag-zzzzzz"]],
        "the text changed while the daemon had not answered"
    );
    assert_eq!(marked(&mut world), [MAPPER_SHORT]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_profile_switch_asks_again_and_marks_only_what_the_new_profile_holds() {
    let stranger = Session {
        profile_id: ProfileID::new("side"),
        ..agent(STRANGER, "Elsewhere")
    };
    let mut world = start(vec![builder(), stranger], vec![], vec![mapper()]);
    let text = format!("{BUILDER_SHORT} {MAPPER_SHORT} 9d2e4f61");
    write(&mut world, 1, &text);
    assert_eq!(marked(&mut world), [BUILDER_SHORT, MAPPER_SHORT]);

    world.daemon.on("resolve_sessions", |r| answer(r, vec![]));
    let side = Profile {
        id: ProfileID::new("side"),
        name: "Side".into(),
        current_desktop_id: "d2".into(),
        ..Profile::default()
    };
    world.daemon.emit(message(ProfilesChangedMessage {
        profiles: vec![profile(), side.clone()],
        ..ProfilesChangedMessage::new()
    }));
    world.daemon.emit(message(ProfileArrangementChangedMessage {
        profile: side,
        desktops: vec![Desktop {
            id: "d2".into(),
            profile_id: ProfileID::new("side"),
            ..desktop(vec![DesktopPane {
                desktop_id: "d2".into(),
                ..pane("t2", "r2")
            }])
        }],
        ..ProfileArrangementChangedMessage::new()
    }));
    world.settle();
    let mut frame = vec![0x01, 2];
    frame.extend_from_slice(b"r2");
    frame.extend_from_slice(&1u32.to_be_bytes());
    frame.extend_from_slice(text.as_bytes());
    world.daemon.emit_frame(frame);
    world.settle();

    assert_eq!(
        asked(&world).last().unwrap(),
        &[BUILDER_SHORT, MAPPER_SHORT]
    );
    let start = (BUILDER_SHORT.len() + MAPPER_SHORT.len() + 2) as u64;
    assert_eq!(marks_in(&mut world, "r2"), [(0, [start, start + 8])]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn resting_on_a_live_sessions_id_shows_its_agent_card_and_return_opens_the_agent() {
    let mut world = start(vec![builder()], vec![], vec![]);
    write(&mut world, 1, &format!("ask {BUILDER_SHORT}"));
    let at = cell(&world, 6, 0);
    world.gesture(|app| app.runtime.pointer_move(at.0, at.1));
    world.advance(Duration::from_millis(100));
    assert!(
        !shown(&world, AGENT_CARD),
        "the card waits for the pointer to rest"
    );
    world.advance(Duration::from_millis(100));
    assert_eq!(
        said(&world, "name").as_deref(),
        Some("Fix the retry uploader")
    );
    let [x, y, ..] = world.screen().bounds(Target::key(AGENT_CARD)).unwrap();
    let id = cell(&world, 4, 0);
    assert!(
        x < id.0 && y > id.1,
        "the card hangs under the id's first cell at {id:?}: {x}, {y}"
    );

    takes_keyboard(&mut world);
    key(&mut world, Key::Enter);
    assert_eq!(sessions_shown(&world), [BUILDER]);
    assert!(!shown(&world, AGENT_CARD));
    assert_eq!(
        inputs(&world),
        [],
        "the card kept its keys from the terminal"
    );
    rests(&mut world);
}

#[test]
fn a_click_with_the_accelerator_opens_a_live_agent_and_a_plain_one_does_not() {
    let mut world = start(vec![builder()], vec![], vec![]);
    write(
        &mut world,
        1,
        &format!("\u{1b}[?1000h{BUILDER_SHORT} plain"),
    );
    let at = cell(&world, 3, 0);
    world.gesture(|app| app.runtime.pointer_move(at.0, at.1));
    assert_eq!(world.runtime().cursor(), Cursor::Text);
    accelerator(&mut world, true);
    assert_eq!(world.runtime().cursor(), Cursor::Pointer);
    accelerator(&mut world, false);
    assert_eq!(world.runtime().cursor(), Cursor::Text);

    opens(&mut world, 3, 0);
    assert_eq!(sessions_shown(&world), [BUILDER]);
    assert_eq!(
        inputs(&world),
        [],
        "the program hears no press that opened an agent"
    );

    world.gesture(|app| {
        app.runtime.pointer_down(at.0, at.1);
        app.runtime.pointer_up(at.0, at.1);
    });
    assert_eq!(sessions_shown(&world).len(), 1);
    assert!(!inputs(&world).is_empty());
    rests(&mut world);
}

/// Answers each seed lookup with the seeds of `archive` whose ids or slugs it names, the newest
/// one per slug, and with the slugs that one seed alone has.
pub(super) fn looks_up(world: &World, archive: Vec<Seed>) {
    world.daemon.on("garden_seeds_lookup", move |r| {
        let asked = |field: &str| -> Vec<String> {
            let names = r[field].as_array().into_iter().flatten();
            names
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        };
        let (ids, slugs) = (asked("ids"), asked("slugs"));
        let resolved = slugs.iter().filter_map(|slug| {
            let mut named = archive.iter().filter(|s| s.step_slug == *slug);
            let only = named.next().filter(|_| named.next().is_none())?;
            Some(ResolvedSlug {
                slug: slug.clone(),
                seed_id: only.id.clone(),
            })
        });
        let resolved = resolved.collect();
        let mut seeds: Vec<Seed> = Vec::new();
        for seed in archive
            .iter()
            .filter(|s| ids.contains(&s.id) || slugs.contains(&s.step_slug))
        {
            let older =
                |held: &Seed| held.step_slug == seed.step_slug && held.created_at < seed.created_at;
            seeds.retain(|held| !older(held));
            if !seeds.iter().any(|held| held.step_slug == seed.step_slug) {
                seeds.push(seed.clone());
            }
        }
        message(attn_protocol::GardenSeedsLookupResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            seeds,
            resolved_slugs: Some(resolved),
            ..attn_protocol::GardenSeedsLookupResultMessage::new()
        })
    });
}

pub(super) fn slugged(id: &str, slug: &str, created_at: &str) -> Seed {
    Seed {
        id: id.into(),
        title: slug.replace('-', " "),
        step_slug: slug.into(),
        created_at: created_at.into(),
        status: "planted".into(),
        rev: 1,
        ..mapped()
    }
}

fn slugs_asked(world: &World) -> Vec<Value> {
    let sent = world.daemon.sent_of("garden_seeds_lookup");
    sent.iter().map(|r| r["slugs"].clone()).collect()
}

#[test]
fn a_click_with_the_accelerator_on_a_seed_slug_opens_the_seed_and_plain_hyphenated_words_stay_plain()
 {
    let held = slugged(SEED, "map-uploader", "2026-11-13T09:00:00Z");
    let mut world = start(vec![], vec![held.clone()], vec![]);
    looks_up(&world, vec![held]);
    write(
        &mut world,
        1,
        &format!("see map-uploader, built-in --map-uploader refactor fix-{SEED} {SEED}-old"),
    );

    assert_eq!(marked(&mut world), ["map-uploader", SEED, SEED]);
    assert_eq!(
        slugs_asked(&world),
        [json!([
            "built-in",
            format!("fix-{SEED}"),
            "map-uploader",
            format!("{SEED}-old")
        ])]
    );
    rest_on(&mut world, 6, 0);
    assert!(shown(&world, SEED_CARD));
    opens(&mut world, 6, 0);
    let opened = world.daemon.sent_of("open_seed");
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["seed_id"], json!(SEED));

    write(&mut world, 2, "\r\nbuilt-in again");
    assert_eq!(
        slugs_asked(&world).len(),
        1,
        "a slug no seed has is asked about once"
    );
    rests(&mut world);
}

#[test]
fn a_terminal_slug_names_a_seed_only_while_no_other_seed_has_it() {
    let older = slugged("s-0ld000", "shared-work", "2026-11-01T09:00:00Z");
    let newer = Seed {
        status: "harvested".into(),
        rev: 2,
        ..slugged("s-new000", "shared-work", "2026-11-20T09:00:00Z")
    };
    let mut world = start(vec![], vec![older.clone()], vec![]);
    let alone = slugged("s-al0ne0", "lone-task", "2026-11-02T09:00:00Z");
    looks_up(&world, vec![older.clone(), alone.clone()]);
    write(&mut world, 1, "shared-work and lone-task");

    assert_eq!(marked(&mut world), ["shared-work", "lone-task"]);

    let unrelated = slugged("s-else00", "another-task", "2026-11-19T09:00:00Z");
    let order = vec![unrelated.id.clone(), older.id.clone()];
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: older.profile_id.clone(),
        order: order.clone(),
        seeds: vec![unrelated],
        total: 2,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
    assert_eq!(
        slugs_asked(&world).len(),
        1,
        "an unrelated plant needs no new lookup"
    );

    looks_up(&world, vec![older.clone(), newer, alone.clone()]);
    let order = vec![older.id.clone()];
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: older.profile_id.clone(),
        order: order.clone(),
        total: 3,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
    assert_eq!(slugs_asked(&world).len(), 2);
    assert_eq!(
        marked(&mut world),
        ["lone-task"],
        "two seeds have the slug, one of them closed and out of the window"
    );
    opens(&mut world, 2, 0);
    assert!(world.daemon.sent_of("open_seed").is_empty());

    looks_up(&world, vec![older.clone(), alone]);
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: older.profile_id.clone(),
        order,
        total: 2,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
    assert_eq!(slugs_asked(&world).len(), 3);
    assert_eq!(marked(&mut world), ["shared-work", "lone-task"]);
    world.advance(Duration::from_secs(1));
    opens(&mut world, 2, 0);
    let opened = world.daemon.sent_of("open_seed");
    let ids: Vec<&Value> = opened.iter().map(|r| &r["seed_id"]).collect();
    assert_eq!(ids, [&json!(older.id)]);
    rests(&mut world);
}

#[test]
fn a_seed_id_inside_a_path_in_a_terminal_of_a_home_elsewhere_opens_the_seed_on_a_click() {
    let reader = DesktopPane {
        session_id: attn_protocol::SessionID::new("s1"),
        ..pane("t1", "r1")
    };
    let mut state = showing(vec![reader], "daemon-1");
    state.sessions = Some(vec![agent("s1", "Reader")]);
    state.seeds_total = Some(1);
    state.seeds = Some(vec![mapped()]);
    let daemon = ledger_daemon(state, vec![]).relaying_to("mac", "oma");
    let mut world = World::start_sized(daemon, (1400.0, 900.0));
    world.open_desktop();
    write(&mut world, 1, &format!("seeds/{SEED}/notes.md"));

    opens(&mut world, 8, 0);
    let opened = world.daemon.sent_of("open_seed");
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["seed_id"], json!(SEED));
    assert!(world.screen().find(Target::key("notice.text")).is_none());
    rests(&mut world);
}

#[test]
fn a_seed_id_inside_a_late_row_of_a_wrapped_url_opens_the_url_not_the_seed() {
    let mut world = start(vec![], vec![mapped()], vec![]);
    let cols = usize::from(world.terminal_size("r1").0);
    let head = "https://accounts.google.com/o/oauth2/v2/auth?token=";
    let before_state = cols * 7 + 4;
    let mid = format!("&state={SEED}&tail=");
    let url = format!(
        "{head}{}{mid}{}",
        "a".repeat(before_state - head.len()),
        "b".repeat(cols * 2)
    );
    write(&mut world, 1, &format!("{url}\r\nbare {SEED}\r\n"));

    opens(&mut world, 12, 7);
    assert_eq!(world.opened_links(), [url.as_str()]);
    assert!(
        world.daemon.sent_of("open_seed").is_empty(),
        "a link wins over a seed id inside its wrapped rows"
    );

    let bare_row = world
        .terminal_text("r1")
        .iter()
        .position(|line| line == &format!("bare {SEED}"))
        .expect("bare seed row is on screen") as u16;
    world.advance(Duration::from_secs(1));
    opens(&mut world, 7, bare_row);
    let opened = world.daemon.sent_of("open_seed");
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["seed_id"], json!(SEED));
    rests(&mut world);
}

fn on_closed_card() -> World {
    let mut world = start(vec![], vec![mapped()], vec![mapper()]);
    write(&mut world, 1, &format!("from {MAPPER_SHORT}"));
    rest_on(&mut world, 8, 0);
    world
}

#[test]
fn resting_on_a_closed_sessions_id_shows_who_it_was_and_offers_resume_its_ledger_row_and_its_seed()
{
    let mut world = on_closed_card();
    assert_eq!(
        said(&world, "name").as_deref(),
        Some("Map where uploads retry")
    );
    assert_eq!(said(&world, "state").as_deref(), Some("closed 3h"));
    assert_eq!(said(&world, "doing").as_deref(), Some("upload-retry-map"));
    assert_eq!(
        buttons(&world, AGENT_CARD),
        [
            &format!("Copy {MAPPER_SHORT}"),
            "Resume: Map where uploads retry",
            "Show Map where uploads retry in the ledger",
            "Open seed Map the uploader",
        ]
    );

    super::copy_ids::click(&mut world, MAPPER_SHORT);
    assert_eq!(
        super::copy_ids::takes_copied(&mut world).as_deref(),
        Some(MAPPER_SHORT)
    );
    world.advance(Duration::from_secs(3));
    assert!(shown(&world, AGENT_CARD), "a copy keeps the card");

    takes_keyboard(&mut world);
    letter(&mut world, "s");
    let opened = world.daemon.sent_of("open_seed");
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["seed_id"], SEED);
    assert_eq!(
        opened[0]["session_id"], "s1",
        "beside the agent that names it"
    );
    rests(&mut world);
}

pub(super) fn resumed(session: &str) -> SessionReopenResultMessage {
    SessionReopenResultMessage {
        success: true,
        result: Some(SessionReopenResult {
            session_id: attn_protocol::SessionID::new(session),
            action: attn_protocol::SessionReopenAction::Reopen,
            ..SessionReopenResult::default()
        }),
        ..SessionReopenResultMessage::new()
    }
}

pub(super) fn reopens(world: &World) -> Vec<(String, String)> {
    let word = |r: &Request, field: &str| r[field].as_str().unwrap_or_default().to_owned();
    let sent = world.daemon.sent_of("session_reopen");
    sent.iter()
        .map(|r| (word(r, "session_id"), word(r, "action")))
        .collect()
}

#[test]
fn a_refused_resume_says_the_ledgers_reason_on_the_card_and_offers_what_the_session_takes_instead()
{
    let mut world = on_closed_card();
    refuse_with(
        &world,
        Some(SessionReopen {
            reason: Some("the worktree /private/tmp/a/b/wt is gone".into()),
            actions: vec![attn_protocol::SessionReopenAction::RecreateWorktreeAndReopen],
            profile_id: ProfileID::new("work"),
            ..SessionReopen::default()
        }),
        "the worktree is gone",
    );
    takes_keyboard(&mut world);
    letter(&mut world, "r");
    assert_eq!(
        said(&world, "doing").as_deref(),
        Some("the worktree …/b/wt is gone")
    );
    assert_eq!(
        buttons(&world, AGENT_CARD)[1],
        "Recreate the worktree: Map where uploads retry"
    );
    assert!(
        world
            .screen()
            .descendants(Target::key(AGENT_CARD))
            .into_iter()
            .filter_map(|n| n.name)
            .any(|words| words == "↵ recreate the worktree")
    );
    key(&mut world, Key::Enter);
    assert_eq!(
        reopens(&world).last(),
        Some(&(MAPPER.into(), "recreate_worktree_and_reopen".into()))
    );

    refuse_with(
        &world,
        Some(SessionReopen {
            reason: Some("its repository is gone".into()),
            profile_id: ProfileID::new("work"),
            ..SessionReopen::default()
        }),
        "its repository is gone",
    );
    letter(&mut world, "r");
    assert_eq!(
        said(&world, "doing").as_deref(),
        Some("its repository is gone")
    );
    assert_eq!(
        buttons(&world, AGENT_CARD),
        [
            &format!("Copy {MAPPER_SHORT}"),
            "Show Map where uploads retry in the ledger",
            "Open seed Map the uploader",
        ],
        "a session nothing can resume offers no resume"
    );
    let asks = reopens(&world).len();
    key(&mut world, Key::Enter);
    assert_eq!(reopens(&world).len(), asks);
    key(&mut world, Key::Escape);
    assert!(!shown(&world, AGENT_CARD));
    rests(&mut world);
}

#[test]
fn a_resume_refused_after_its_card_closed_says_so_in_a_notice() {
    let mut world = on_closed_card();
    let held = hold(&world, "session_reopen");
    takes_keyboard(&mut world);
    letter(&mut world, "r");
    key(&mut world, Key::Escape);
    let request = held.lock().unwrap()[0].clone();
    world.daemon.reply_to(
        &request,
        SessionReopenResultMessage {
            error: Some("the outpost is asleep".into()),
            ..SessionReopenResultMessage::new()
        },
    );
    world.settle();
    let screen = world.screen();
    let said: Vec<String> = screen
        .descendants(Target::key("notice.card"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect();
    assert!(
        said.iter().any(|w| w.contains("the outpost is asleep")),
        "{said:?}"
    );
}

#[test]
fn l_opens_the_ledger_on_the_closed_session_and_leaves_the_saved_filters_alone() {
    let old = mapper();
    let newer = closed(entry("docs", "Docs pass", 30), "user");
    let mut world = start(vec![], vec![], vec![old]);
    world.daemon.on("session_list", move |r| {
        super::ledger::page(r, vec![newer.clone()])
    });
    write(&mut world, 1, MAPPER_SHORT);
    rest_on(&mut world, 3, 0);
    takes_keyboard(&mut world);
    letter(&mut world, "l");
    assert!(!shown(&world, AGENT_CARD));
    assert_eq!(query_text(&world), MAPPER_SHORT);
    assert_eq!(
        rows(&world),
        [MAPPER],
        "a session older than the ledger's first page is there"
    );
    assert_eq!(world.daemon.sent_of("set_setting").len(), 0);

    super::ledger::click(&mut world, "ledger.query.field");
    world.gesture(|app| app.press("mod+a"));
    key(&mut world, Key::Backspace);
    assert_eq!(
        rows(&world),
        ["docs", MAPPER],
        "clearing the query shows the rest"
    );
    assert_eq!(world.daemon.sent_of("set_setting").len(), 0);
}

/// The main window on Home, `s1`'s terminal popped out into its own window, and the builder in
/// a tile docked on the same desktop. The daemon makes the tile it is asked to show active.
pub(super) fn popped_out(
    seeds: Vec<Seed>,
    ledger: Vec<SessionLedgerEntry>,
    asks: Vec<Ask>,
) -> (World, String) {
    let mut state = showing(vec![], "daemon-1");
    state.sessions = Some(vec![agent("s1", "Reader"), builder()]);
    state.desktops = Some(vec![beside_popped_out("t1")]);
    state.seeds_total = Some(seeds.len() as i64);
    state.seeds = Some(seeds);
    state.asks = Some(asks);
    let world = World::start_sized(ledger_daemon(state, ledger.clone()), (1400.0, 900.0));
    world
        .daemon
        .on("resolve_sessions", move |r| {
            answer(r, ledger.iter().map(|e| resolved(r, e)).collect())
        })
        .on("desktop_show_session", |r| {
            let pane = if r["session_id"] == BUILDER {
                "t2"
            } else {
                "t3"
            };
            vec![arranged(pane), shown_at("desktop_show_session", pane)]
        })
        .on("open_seed", |r| {
            vec![
                message(OpenSeedResultMessage {
                    request_id: r["request_id"].as_str().map(str::to_owned),
                    success: true,
                    seed_id: SEED.into(),
                    desktop_id: Some("d1".into()),
                    tile_id: Some("tile-seed".into()),
                    ..OpenSeedResultMessage::new()
                }),
                arranged("t2"),
                arranged("tile-seed"),
            ]
        })
        .on("desktop_show_leaf", |_| {
            shown_at("desktop_show_leaf", "tile-seed")
        })
        .on("session_reopen", |_| message(resumed(MAPPER)));
    let window = world.tile_windows()[0].key.clone();
    assert!(!shown(&world, "terminal.r2"), "the main window is on Home");
    (world, window)
}

fn beside_popped_out(active: &str) -> Desktop {
    let of = |session: &str, n: u8| DesktopPane {
        session_id: attn_protocol::SessionID::new(session),
        ..pane(&format!("t{n}"), &format!("r{n}"))
    };
    let mut popped = tree::pane("t1");
    popped["window"] = json!({"x": 10, "y": 20, "width": 900, "height": 600});
    let mut row = vec![popped, tree::pane("t2")];
    let mut panes = vec![of("s1", 1), of(BUILDER, 2)];
    match active {
        "t3" => {
            row.push(tree::pane("t3"));
            panes.push(of(MAPPER, 3));
        }
        "tile-seed" => row.push(json!({
            "type": "tile",
            "tile_id": "tile-seed",
            "tile_kind": "seed",
            "tile_params": SEED,
            "tile_session_id": "s1",
        })),
        _ => {}
    }
    Desktop {
        tree_json: tree::row(row).to_string(),
        active_pane_id: active.into(),
        ..desktop(panes)
    }
}

fn arranged(active: &str) -> Value {
    message(ProfileArrangementChangedMessage {
        profile: profile(),
        desktops: vec![Desktop {
            revision: 2,
            ..beside_popped_out(active)
        }],
        ..ProfileArrangementChangedMessage::new()
    })
}

fn shown_at(action: &str, pane: &str) -> Value {
    json!({
        "event": "profile_action_result",
        "action": action,
        "success": true,
        "profile_id": "work",
        "desktop_id": "d1",
        "pane_id": pane,
    })
}

fn first_row(app: &Driver, col: u16) -> (f32, f32) {
    let (rect, _) = app.runtime.presented("terminal.r1").expect("r1 is drawn");
    let metrics = attn_term::Metrics::of(attn_term::FONT_SIZE);
    (
        rect[0] + (f32::from(col) + 0.5) * metrics.cell_w,
        rect[1] + metrics.cell_h / 2.0,
    )
}

fn rest_in(world: &mut World, window: &str, col: u16) {
    world.tile_gesture(window, |app| {
        let (x, y) = first_row(app, col);
        app.runtime.pointer_move(x, y);
    });
    world.advance(Duration::from_millis(200));
}

fn shown_in(world: &World, window: &str, key: &str) -> bool {
    world.tile_screen(window).find(Target::key(key)).is_some()
}

/// Takes the open card's keyboard in tile window `window` and presses `key` there.
fn card_key(world: &mut World, window: &str, key: Key) {
    world.tile_gesture(window, |app| app.press(into_card()));
    world.tile_gesture(window, |app| {
        app.key(KeyEvent {
            key,
            mods: Mods::default(),
        })
    });
}

fn opens_in(world: &mut World, window: &str, col: u16) {
    rest_in(world, window, col);
    world.tile_gesture(window, |app| app.hold(held_accelerator()));
    world.tile_gesture(window, |app| {
        let (x, y) = first_row(app, col);
        app.runtime.pointer_down(x, y);
        app.runtime.pointer_up(x, y);
    });
    world.tile_gesture(window, |app| app.hold(Mods::default()));
}

/// Asserts that the main window shows the tile `pane` holding its keyboard, so a key typed there
/// goes to the terminal `runtime` it shows, if it shows one.
fn main_has(world: &mut World, pane: &str, runtime: Option<&str>) {
    let window = world.automate("state", json!({"of": "window"})).unwrap();
    assert_eq!(window["view"], "Desktop");
    assert_eq!(window["keyboard"]["pane"], pane);
    assert!(shown(world, &format!("tile.{pane}")));
    if let Some(runtime) = runtime {
        world.gesture(|app| app.type_text("x"));
        let typed = world.daemon.sent_of("pty_input");
        assert_eq!(typed.len(), 1);
        assert_eq!(typed[0]["id"], runtime);
    }
}

pub(super) fn is_at_rest(world: &mut World) -> bool {
    world.advance(Duration::from_secs(1));
    world.runtime_is_at_rest() && world.tile_windows_are_at_rest()
}

#[test]
fn a_live_agents_id_in_a_popped_out_terminal_shows_its_card_there_and_opens_the_agent_in_the_main_window()
 {
    let by_click = |world: &mut World, window: &str| opens_in(world, window, 3);
    let by_card = |world: &mut World, window: &str| {
        rest_in(world, window, 3);
        assert!(shown_in(world, window, AGENT_CARD));
        assert!(!shown(world, AGENT_CARD), "the main window shows no card");
        card_key(world, window, Key::Enter);
    };
    let by_seed_card = |world: &mut World, window: &str| {
        rest_in(world, window, 13);
        assert!(shown_in(world, window, SEED_CARD));
        let go = format!("{SEED_CARD}.agent");
        world.tile_gesture(window, |app| app.click(Target::key(go)));
    };
    let ways: [fn(&mut World, &str); 3] = [by_click, by_card, by_seed_card];
    for way in ways {
        let tended = Seed {
            last_execution_id: Some(attn_protocol::SessionID::new(BUILDER)),
            ..mapped()
        };
        let (mut world, window) = popped_out(vec![tended], vec![], vec![]);
        write(&mut world, 1, &format!("{BUILDER_SHORT} {SEED}"));
        way(&mut world, &window);
        assert_eq!(sessions_shown(&world), [BUILDER]);
        assert!(!shown_in(&world, &window, AGENT_CARD));
        assert!(!shown_in(&world, &window, SEED_CARD));
        main_has(&mut world, "t2", Some("r2"));
        assert!(is_at_rest(&mut world));
    }
}
