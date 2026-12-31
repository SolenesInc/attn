#![expect(clippy::unwrap_used, reason = "integration test helpers")]

#[global_allocator]
static ALLOCATOR: attn_testkit::allocations::Counting = attn_testkit::allocations::Counting;

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    Ask, AskPart, AskQuestion, AttachResultMessage, Desktop, DesktopPane,
    GardenSeedsChangedMessage, InitialStateMessage, Profile, ProfileID, Seed, Session,
    SessionStateChangedMessage,
};
use attn_testkit::allocations::made_here;
use attn_testkit::{Daemon, Target, World, key_event, message, tree};
use serde_json::{Value, json};

const OTHER_DESKTOPS: usize = 20;
/// The allocations a streamed frame may add for each desktop the window does not show. Reading
/// the desktops' layouts on every frame cost about 180 each, and reading each desktop's seed
/// tiles about 4; with the seeds the desktops show read once per layout, it adds less than 1.
const PER_OTHER_DESKTOP: u64 = 2;
/// Lines that fill the terminal before the agent starts redrawing its rows.
const FILLING_LINES: u32 = 60;

fn profile() -> Profile {
    Profile {
        id: ProfileID::new("work"),
        name: "Work".into(),
        current_desktop_id: "d1".into(),
        ..Profile::default()
    }
}

fn pane(id: &str, runtime: &str) -> DesktopPane {
    DesktopPane {
        desktop_id: "d1".into(),
        pane_id: id.into(),
        runtime_id: attn_protocol::TerminalID::new(runtime),
        title: format!("Agent {id}"),
        kind: attn_protocol::LayoutPaneKind::Agent,
        ..DesktopPane::default()
    }
}

fn desktop(panes: Vec<DesktopPane>) -> Desktop {
    Desktop {
        id: "d1".into(),
        name: "d1".into(),
        active_pane_id: panes.first().map(|p| p.pane_id.clone()).unwrap_or_default(),
        tree_json: tree::panes_in_a_row(
            &panes.iter().map(|p| p.pane_id.as_str()).collect::<Vec<_>>(),
        ),
        panes,
        profile_id: ProfileID::new("work"),
        ..Desktop::default()
    }
}

fn output(world: &World, seq: u32, data: &[u8]) {
    let mut frame = vec![0x01, 2, b'r', b'1'];
    frame.extend_from_slice(&seq.to_be_bytes());
    frame.extend_from_slice(data);
    world.daemon.emit_frame(frame);
}

fn other_desktop(n: usize) -> Desktop {
    let id = |kind: &str| format!("{kind}{n}");
    let mut seed = tree::tile(&id("seed"), "seed");
    seed["tile_params"] = Value::from("s-abcdef");
    let mut document = tree::tile(&id("doc"), "markdown");
    document["tile_params"] = Value::from(r#"{"path":"/repo/plan.md"}"#);
    let mut columns = vec![seed, document];
    columns.extend((0..4).map(|i| tree::pane(&format!("{}-{i}", id("pane")))));
    Desktop {
        id: id("desktop"),
        name: id("desktop"),
        profile_id: ProfileID::new("work"),
        order_key: format!("{n:03}"),
        tree_json: tree::row(columns).to_string(),
        ..Desktop::default()
    }
}

/// What each frame costs while an agent redraws rows of the one terminal on screen, as a
/// terminal UI does, so the cursor the input method's caret follows lands somewhere new each
/// frame: the allocations each window frame makes, which holds however many frames a loaded
/// machine takes to settle a line, and the frames that painted the window anew.
struct Streamed {
    allocations: u64,
    paints: u64,
}

fn per_streamed_frame(others: usize) -> Streamed {
    let mut desktops = vec![desktop(vec![pane("t1", "r1")])];
    desktops.extend((0..others).map(other_desktop));
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![profile()]),
        desktops: Some(desktops),
        daemon_instance_id: Some("daemon-1".into()),
        ..InitialStateMessage::new()
    });
    daemon.on("attach_session", |request| {
        message(AttachResultMessage {
            id: attn_protocol::TerminalID::new(request["id"].as_str().unwrap()),
            success: true,
            running: Some(true),
            ..AttachResultMessage::new()
        })
    });
    daemon.on("pty_resize", |_| ());
    let mut world = World::start(daemon);
    world.open_desktop();
    for seq in 1..=FILLING_LINES {
        output(&world, seq, b"warming up\r\n");
        world.settle();
    }
    let (frames, window_frames, made, paints) = (
        world.terminal_frames(),
        world.window_frames(),
        made_here(),
        world.runtime().paint_count(),
    );
    for seq in FILLING_LINES + 1..=FILLING_LINES + 100 {
        let redrawn = format!("\x1b[{};1Hthe agent redraws this row\x1b[K", 1 + seq % 20);
        output(&world, seq, redrawn.as_bytes());
        world.settle();
    }
    assert_eq!(
        world.terminal_frames() - frames,
        100,
        "each line drew a frame"
    );
    assert!(world.runtime_is_at_rest());
    Streamed {
        allocations: (made_here() - made) / (world.window_frames() - window_frames) as u64,
        paints: world.runtime().paint_count() - paints,
    }
}

#[test]
fn a_streaming_terminal_frame_does_no_work_for_the_desktops_off_screen() {
    let alone = per_streamed_frame(0);
    let beside_others = per_streamed_frame(OTHER_DESKTOPS);

    assert!(
        beside_others.allocations <= alone.allocations + OTHER_DESKTOPS as u64 * PER_OTHER_DESKTOP,
        "a frame made {} allocations on the only desktop and {} beside {OTHER_DESKTOPS} others",
        alone.allocations,
        beside_others.allocations,
    );
    assert_eq!(
        beside_others.paints, 0,
        "the terminal's cells are all a streamed frame changes, yet the window painted {} \
         frames again while 100 frames streamed, the sidebar's row for each desktop among them",
        beside_others.paints,
    );
}

#[test]
fn typing_in_an_ask_does_not_reparse_its_markdown_prose_on_each_keystroke() {
    let open_asks =
        match Keymap::from_setting(None, attn_testkit::platform()).binding(&Action::DockAsks) {
            Some(Binding::Chord(chord)) => key_event(&chord),
            other => panic!("{} has no single chord: {other:?}", Action::DockAsks.id()),
        };
    let measure = |paragraphs: usize| -> u64 {
        let mut body = String::from("# Details\n\n");
        for i in 0..paragraphs {
            body.push_str(&format!(
                "Paragraph {i} with **bold**, `code`, and [a link](https://example.test/{i}).\n\n"
            ));
        }
        let ask = Ask {
            id: "a-prose".into(),
            session_id: attn_protocol::SessionID::new("api"),
            subject: "Review".into(),
            base_dir: "/tmp/api".into(),
            created_at: "2026-11-12T08:55:00Z".into(),
            parts: vec![
                AskPart {
                    markdown: Some(body),
                    ..AskPart::default()
                },
                AskPart {
                    question: Some(AskQuestion {
                        key: "q1".into(),
                        kind: attn_protocol::AskQuestionKind::Text,
                        prompt: "Your thoughts?".into(),
                        ..AskQuestion::default()
                    }),
                    ..AskPart::default()
                },
            ],
            ..Ask::default()
        };
        let session = Session {
            id: attn_protocol::SessionID::new("api"),
            label: "api".into(),
            state: attn_protocol::SessionState::Working,
            profile_id: ProfileID::new("work"),
            ..Session::default()
        };
        let daemon = Daemon::scripted().state(InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![profile()]),
            desktops: Some(vec![desktop(vec![pane("p-api", "api")])]),
            sessions: Some(vec![session]),
            asks: Some(vec![ask]),
            ..InitialStateMessage::new()
        });
        let mut world = World::start(daemon);
        world.gesture(|app| app.key(open_asks.clone()));
        world.gesture(|app| app.click(Target::key("asks.q.q1.text.field")));
        world.settle();
        world.gesture(|app| app.type_text("a"));
        world.settle();

        let before = made_here();
        for ch in ["b", "c", "d", "e", "f", "g", "h", "i", "j", "k"] {
            world.gesture(|app| app.type_text(ch));
            world.settle();
        }
        let after = made_here();
        world.advance(std::time::Duration::from_secs(2));
        let wake = world
            .runtime()
            .wake_deadline()
            .map(|at| at - world.now().as_secs_f64());
        assert!(
            !world.runtime().animating && wake.is_none_or(|s| s > 25.0),
            "Asks repaints while idle: animating={} wake={wake:?}",
            world.runtime().animating
        );
        (after - before) / 10
    };

    let small = measure(2);
    let large = measure(60);
    assert!(
        large <= small + 500,
        "typing in an ask scaled with markdown size: {small} allocs/key (2 paragraphs) vs {large} allocs/key (60 paragraphs)"
    );
}

const NAMED_SEED: &str = "s-7k3f9m";
const NAMED_AGENT: &str = "3f9a2c4e-8b1d-4c6e-9a7f-2d5e8c1b4a6f";

fn seed(id: &str, status: &str) -> Seed {
    Seed {
        id: id.into(),
        title: id.into(),
        status: status.into(),
        profile_id: ProfileID::new("work"),
        ..Seed::default()
    }
}

fn chat_naming_things(paragraphs: usize) -> World {
    let names = format!(
        "[The map](attn://seed/{NAMED_SEED}) is with [Heron](attn://session/{NAMED_AGENT}), \
         who reads `{NAMED_SEED}`.\n\n"
    );
    let agent = |id: &str, kind: &str| Session {
        id: attn_protocol::SessionID::new(id),
        label: id.into(),
        agent: "claude".into(),
        kind: attn_protocol::SessionKind::from_wire(kind),
        state: attn_protocol::SessionState::Working,
        profile_id: ProfileID::new("work"),
        ..Session::default()
    };
    let chat = DesktopPane {
        session_id: attn_protocol::SessionID::new("chat"),
        kind: attn_protocol::LayoutPaneKind::Chat,
        ..pane("p1", "")
    };
    let settings = [("modules_enabled", "true"), ("chat_agents_enabled", "true")];
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![profile()]),
        desktops: Some(vec![desktop(vec![chat])]),
        daemon_instance_id: Some("daemon-1".into()),
        settings: Some(settings.map(|(k, v)| (k.into(), v.into())).into()),
        sessions: Some(vec![
            agent("chat", "chat"),
            agent(NAMED_AGENT, "agent"),
            agent("other", "agent"),
        ]),
        seeds: Some(vec![
            seed(NAMED_SEED, "growing"),
            seed("s-0ther7", "growing"),
        ]),
        seeds_total: Some(2),
        ..InitialStateMessage::new()
    });
    let mut world = World::start(daemon);
    world.open_desktop();
    let rows =
        json!([{"_tag": "assistant", "id": "a1", "entry": 1, "text": names.repeat(paragraphs)}]);
    let timeline = json!({"conversation": "c1", "rows": rows, "state": {}});
    let load = json!([{"_tag": "timeline", "timeline": timeline}]);
    (world.daemon).deliver("wire-client/chat", 1, true, &load);
    world.settle();
    world
}

fn seed_turns(world: &mut World, id: &str, status: &str) {
    world.daemon.emit(GardenSeedsChangedMessage {
        profile_id: ProfileID::new("work"),
        order: vec![NAMED_SEED.into(), "s-0ther7".into()],
        seeds: vec![seed(id, status)],
        total: 2,
        ..GardenSeedsChangedMessage::new()
    });
    world.settle();
}

fn agent_turns(world: &mut World, id: &str, state: &str) {
    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            id: attn_protocol::SessionID::new(id),
            label: id.into(),
            agent: "claude".into(),
            kind: attn_protocol::SessionKind::from_wire("agent"),
            state: attn_protocol::SessionState::from_wire(state),
            profile_id: ProfileID::new("work"),
            ..Session::default()
        },
        ..SessionStateChangedMessage::new()
    });
    world.settle();
}

/// The allocations 58 more paragraphs that each name a seed and an agent add to one state change,
/// the mean of ten changes.
fn added_by_a_longer_chat(change: fn(&mut World, &str, &str), id: &str, states: [&str; 2]) -> u64 {
    let per_change = |paragraphs: usize| {
        let mut world = chat_naming_things(paragraphs);
        for state in states {
            change(&mut world, id, state);
        }
        let before = made_here();
        for state in states.repeat(5) {
            change(&mut world, id, state);
        }
        (made_here() - before) / 10
    };
    let short = per_change(2);
    per_change(60).saturating_sub(short)
}

/// Measured 45 for a thing the chat does not name, and 10,432 for one it does.
const DRAWS_NO_TEXT: u64 = 1_000;

#[test]
fn a_change_of_a_seed_or_an_agent_draws_a_chat_again_only_when_the_chat_names_it() {
    let turned = ["pending_approval", "working"];
    let grown = ["parked", "growing"];
    for (other, named) in [
        (
            added_by_a_longer_chat(seed_turns, "s-0ther7", grown),
            added_by_a_longer_chat(seed_turns, NAMED_SEED, grown),
        ),
        (
            added_by_a_longer_chat(agent_turns, "other", turned),
            added_by_a_longer_chat(agent_turns, NAMED_AGENT, turned),
        ),
    ] {
        assert!(
            other < DRAWS_NO_TEXT && DRAWS_NO_TEXT < named,
            "58 more paragraphs added {other} allocations to a change of a thing they do not \
             name and {named} to a change of one they do",
        );
    }
}

#[test]
fn a_chat_full_of_marks_paints_nothing_while_nothing_happens() {
    let mut world = chat_naming_things(60);
    seed_turns(&mut world, NAMED_SEED, "harvested");
    world.advance(std::time::Duration::from_secs(2));
    let paints = world.runtime().paint_count();
    for _ in 0..60 {
        world.advance(std::time::Duration::from_secs(1));
    }
    assert_eq!(world.runtime().paint_count(), paints);
    assert!(world.runtime_is_at_rest());
}
