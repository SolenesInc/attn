#[global_allocator]
static ALLOCATOR: attn_testkit::allocations::Counting = attn_testkit::allocations::Counting;

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    Ask, AskPart, AskQuestion, AttachResultMessage, Desktop, DesktopPane, InitialStateMessage,
    Profile, Session,
};
use attn_testkit::allocations::made_here;
use attn_testkit::{Daemon, Target, World, key_event, message, tree};
use serde_json::Value;

const OTHER_DESKTOPS: usize = 20;
/// The allocations a streamed frame may add for each desktop the window does not show. Reading
/// the desktops' layouts on every frame cost about 180 each, and reading each desktop's seed
/// tiles about 4; with the seeds the desktops show read once per layout, it adds less than 1.
const PER_OTHER_DESKTOP: u64 = 2;
/// Lines that fill the terminal before the agent starts redrawing its rows.
const FILLING_LINES: u32 = 60;

fn profile() -> Profile {
    Profile {
        id: "work".into(),
        name: "Work".into(),
        current_desktop_id: "d1".into(),
        ..Profile::default()
    }
}

fn pane(id: &str, runtime: &str) -> DesktopPane {
    DesktopPane {
        desktop_id: "d1".into(),
        pane_id: id.into(),
        runtime_id: runtime.into(),
        title: format!("Agent {id}"),
        kind: "agent".into(),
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
        profile_id: "work".into(),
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
        profile_id: "work".into(),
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
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![profile()]),
        desktops: Some(desktops),
        daemon_instance_id: Some("daemon-1".into()),
        ..InitialStateMessage::new()
    });
    daemon.on("attach_session", |request| {
        message(AttachResultMessage {
            id: request["id"].as_str().unwrap().into(),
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
            session_id: "api".into(),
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
                        kind: "text".into(),
                        prompt: "Your thoughts?".into(),
                        ..AskQuestion::default()
                    }),
                    ..AskPart::default()
                },
            ],
            ..Ask::default()
        };
        let session = Session {
            id: "api".into(),
            label: "api".into(),
            state: "working".into(),
            profile_id: "work".into(),
            ..Session::default()
        };
        let daemon = Daemon::scripted().state(InitialStateMessage {
            selected_profile_id: Some("work".into()),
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
