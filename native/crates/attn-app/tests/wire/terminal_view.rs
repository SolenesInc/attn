use crate::wire::mac;
use attn_protocol::AttachResultMessage;
use attn_term::{FONT_SIZE, Metrics, SNAPSHOT_FORMAT};
use attn_testkit::{World, message};
use rune::{Key, KeyEvent, Mods, PhysicalInput, WheelEvent};
use serde_json::{Value, json};

use super::terminal::{attached, cell, inputs, one_terminal, output, pointed, snapshot_of, typed};

/// The terminal's copy key: ⌘C on macOS, Ctrl+Shift+C elsewhere, where Ctrl+C is the shell's.
pub(crate) fn copy_key() -> &'static str {
    if mac() { "mod+c" } else { "mod+shift+c" }
}

/// The terminal's paste key: ⌘V on macOS, Ctrl+Shift+V elsewhere, where Ctrl+V is the shell's.
pub(crate) fn paste_key() -> &'static str {
    if mac() { "mod+v" } else { "mod+shift+v" }
}

/// The copy-command key, which copies a selection as Markdown: ⇧⌘C on macOS, Ctrl+Alt+C
/// elsewhere.
pub(crate) fn copy_command_key() -> &'static str {
    if mac() { "mod+shift+c" } else { "ctrl+alt+c" }
}

pub(crate) fn view(world: &mut World) -> Value {
    world.terminal_view("r1").expect("r1 is drawn")
}

fn washes(world: &mut World) -> Vec<(u64, [u64; 2])> {
    view(world)["overlays"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["kind"] == "Wash")
        .map(|o| {
            let cols = o["cols"].as_array().unwrap();
            (
                o["row"].as_u64().unwrap(),
                [cols[0].as_u64().unwrap(), cols[1].as_u64().unwrap()],
            )
        })
        .collect()
}

pub(crate) fn copied(world: &mut World) -> Option<String> {
    world.clipboard.text().map(|t| t.to_string())
}

/// Turns the wheel `rows` rows over terminal r1, positive toward the history.
pub(crate) fn wheel(world: &mut World, rows: f32) {
    let at = cell(world, 1, 1);
    let row = Metrics::of(FONT_SIZE).cell_h;
    world.gesture(|app| {
        app.runtime
            .wheel_event(WheelEvent::new(0.0, rows * row).at(at.0, at.1))
    });
}

fn drag(world: &mut World, from: (u16, u16), to: (u16, u16)) {
    let (a, b) = (cell(world, from.0, from.1), cell(world, to.0, to.1));
    world.gesture(|app| {
        app.runtime.pointer_down(a.0, a.1);
        app.runtime.pointer_move(b.0, b.1);
        app.runtime.pointer_up(b.0, b.1);
    });
}

fn numbered(from: u32, to: u32) -> Vec<u8> {
    (from..=to)
        .map(|n| format!("line-{n}\r\n"))
        .collect::<String>()
        .into_bytes()
}

#[test]
fn the_wheel_scrolls_the_view_through_a_long_history_and_a_scrolled_view_keeps_its_rows() {
    let mut world = World::start(one_terminal());
    world.open_desktop();
    output(&world, 1, &numbered(1, 5000));
    world.settle();
    let bottom = world.terminal_text("r1");
    assert_eq!(view(&mut world)["scrolled_back"], 0);
    let rows = world.terminal_size("r1").1;
    assert_eq!(view(&mut world)["cursor"], json!([0, rows - 1]));

    wheel(&mut world, 10.0);
    assert_eq!(view(&mut world)["scrolled_back"], 10);
    assert_eq!(
        view(&mut world)["cursor"],
        Value::Null,
        "the cursor's row is below the view"
    );
    wheel(&mut world, -5.0);
    assert_eq!(view(&mut world)["cursor"], Value::Null);
    wheel(&mut world, 5.0);
    let scrolled = world.terminal_text("r1");
    assert_eq!(scrolled[10], bottom[0], "the view moved ten rows back");

    output(&world, 2, &numbered(5001, 5005));
    world.settle();
    assert_eq!(
        world.terminal_text("r1"),
        scrolled,
        "output leaves a scrolled-back view on its rows"
    );
    assert_eq!(view(&mut world)["scrolled_back"], 15);

    wheel(&mut world, 100_000.0);
    assert_eq!(world.terminal_text("r1")[0], "line-1");

    wheel(&mut world, -100_000.0);
    assert_eq!(view(&mut world)["scrolled_back"], 0);
    output(&world, 3, b"line-5006\r\n");
    world.settle();
    let rows = world.terminal_text("r1");
    assert!(
        rows.iter().any(|r| r == "line-5006"),
        "a view at the screen follows output: {rows:?}"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_covered_window_reports_the_scroll_and_the_selection_its_input_made_without_drawing() {
    let mut world = World::start(one_terminal());
    world.open_desktop();
    output(&world, 1, &numbered(1, 200));
    world.settle();
    world.cover(true);
    let drawn = world.terminal_frames();

    wheel(&mut world, 10.0);
    assert_eq!(view(&mut world)["scrolled_back"], 10);
    drag(&mut world, (0, 2), (5, 3));
    assert!(
        view(&mut world)["overlays"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["kind"] == "Wash"),
        "the drag's selection is over the view"
    );
    assert_eq!(
        world.terminal_frames(),
        drawn,
        "the covered window drew nothing"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_restored_snapshot_keeps_its_history_and_keys_follow_the_modes_set_after_it() {
    let daemon = one_terminal();
    let history: Vec<u8> = (1..=40)
        .map(|n| format!("row-{n:04} tail\r\n"))
        .collect::<String>()
        .into_bytes();
    daemon.on("attach_session", move |request| {
        message(AttachResultMessage {
            id: attn_protocol::TerminalID::new(request["id"].as_str().unwrap()),
            last_seq: Some(10),
            snapshot: Some(snapshot_of(&history, SNAPSHOT_FORMAT)),
            ..attached()
        })
    });
    let mut world = World::start(daemon);
    world.open_desktop();
    assert_eq!(inputs(&world), []);
    wheel(&mut world, 100_000.0);
    assert_eq!(world.terminal_text("r1")[0], "row-0001 tail");

    output(&world, 11, b"m\x1b[?1h");
    world.settle();
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Up,
            mods: Mods::default(),
        })
    });
    assert_eq!(inputs(&world), [typed("\x1bOA")]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_drag_selects_and_copies_a_click_clears_it_and_the_copy_key_never_reaches_the_program() {
    let mut world = World::start(one_terminal());
    world.open_desktop();
    output(&world, 1, b"alpha beta\r\n  gamma delta\r\n\x1b[>1u");
    world.settle();
    world.clipboard.set_text("kept");
    world.gesture(|app| app.press(copy_key()));
    assert_eq!(
        inputs(&world),
        [],
        "the copy key with nothing selected reaches no program"
    );
    assert_eq!(copied(&mut world).as_deref(), Some("kept"));

    let (a, b) = (cell(&world, 0, 0), cell(&world, 6, 1));
    world.gesture(|app| app.runtime.pointer_down(a.0, a.1));
    let commits = world.runtime().stats.commits;
    world.gesture(|app| {
        app.runtime.pointer_move(b.0, b.1);
        app.runtime.pointer_up(b.0, b.1);
    });

    assert_eq!(copied(&mut world).as_deref(), Some("alpha beta\ngamma"));
    let cols = u64::from(world.terminal_size("r1").0);
    assert_eq!(washes(&mut world), [(0, [0, cols]), (1, [0, 7])]);
    assert_eq!(view(&mut world)["copies"], "alpha beta\ngamma");
    assert_eq!(
        world.runtime().stats.commits,
        commits,
        "dragging a selection runs no view"
    );

    world.clipboard.set_text("something else");
    world.gesture(|app| app.press(copy_key()));
    assert_eq!(copied(&mut world).as_deref(), Some("alpha beta\ngamma"));
    assert_eq!(inputs(&world), [], "the copy key reaches no program");

    let c = cell(&world, 2, 0);
    world.clipboard.set_text("kept");
    world.gesture(|app| {
        app.runtime.pointer_down(c.0, c.1);
        app.runtime.pointer_up(c.0, c.1);
    });
    assert_eq!(washes(&mut world), [], "a click clears the selection");
    assert_eq!(
        copied(&mut world).as_deref(),
        Some("kept"),
        "a click copies nothing"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_program_that_tracks_the_mouse_hears_the_drag_unless_alt_holds_it_for_a_selection() {
    let mut world = World::start(one_terminal());
    world.open_desktop();
    output(&world, 1, b"alpha beta\r\n\x1b[?1000h\x1b[?1006h");
    world.settle();
    drag(&mut world, (0, 0), (4, 0));
    assert_eq!(washes(&mut world), []);
    assert_eq!(copied(&mut world), None);
    assert_eq!(
        inputs(&world),
        [pointed("\x1b[<0;1;1M"), pointed("\x1b[<0;5;1m")]
    );

    world.gesture(|app| {
        app.runtime.physical_input(PhysicalInput::Modifiers(Mods {
            alt: true,
            ..Mods::default()
        }))
    });
    drag(&mut world, (0, 0), (4, 0));
    assert_eq!(copied(&mut world).as_deref(), Some("alpha"));
    assert_eq!(inputs(&world).len(), 2, "the program heard nothing more");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_selection_stays_on_its_rows_as_the_view_scrolls() {
    let mut world = World::start(one_terminal());
    world.open_desktop();
    output(&world, 1, &numbered(1, 100));
    world.settle();
    drag(&mut world, (0, 2), (6, 2));
    assert_eq!(washes(&mut world), [(2, [0, 7])]);
    let selected = copied(&mut world).unwrap();

    wheel(&mut world, 3.0);
    assert_eq!(washes(&mut world), [(5, [0, 7])]);
    assert_eq!(world.terminal_text("r1")[5], selected);

    let rows = world.terminal_text("r1").len() as f32;
    wheel(&mut world, rows);
    assert_eq!(
        washes(&mut world),
        [],
        "a row scrolled out of view keeps no wash at the edge"
    );
    wheel(&mut world, -rows);
    assert_eq!(washes(&mut world), [(5, [0, 7])]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_selection_on_a_programs_screen_follows_its_text_when_the_wheel_scrolls_the_program() {
    let mut world = World::start(one_terminal());
    world.open_desktop();
    output(
        &world,
        1,
        b"\x1b[?1049h\x1b[Hheading\r\nselected first\r\nfooter",
    );
    world.settle();
    drag(&mut world, (0, 1), (13, 1));
    assert_eq!(copied(&mut world).as_deref(), Some("selected first"));

    wheel(&mut world, 1.0);
    assert_eq!(inputs(&world), [typed("\x1b[A")]);
    output(
        &world,
        2,
        b"\x1b[2J\x1b[Holder\r\nheading\r\nselected first\r\nfooter",
    );
    world.settle();
    assert_eq!(washes(&mut world), [(2, [0, 14])]);

    output(&world, 3, b"\x1b[2J\x1b[Hsomething else");
    world.settle();
    assert_eq!(washes(&mut world), [], "the wash goes when its text does");
    world.clipboard.set_text("other");
    world.gesture(|app| app.press(copy_key()));
    assert_eq!(copied(&mut world).as_deref(), Some("selected first"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_paste_key_pastes_text_and_a_pasted_image_sends_the_ctrl_v_byte_for_the_agent_to_read() {
    let mut world = World::start(one_terminal());
    world.open_desktop();
    world.clipboard.set_text("echo pasted\nls");
    world.gesture(|app| app.press(paste_key()));
    assert_eq!(inputs(&world), [typed("echo pasted\rls")]);

    output(&world, 1, b"\x1b[?2004h");
    world.settle();
    let png: Vec<u8> = [
        &b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..],
        &1u32.to_be_bytes(),
        &1u32.to_be_bytes(),
        &[0u8; 8],
    ]
    .concat();
    let image = rune::ClipboardImage::from_png(png).expect("a PNG header");
    world.gesture(|app| {
        app.runtime
            .paste_content(rune::ClipboardContent::new("ignored").with_image(image))
    });
    assert_eq!(inputs(&world), [typed("echo pasted\rls"), typed("\x16")]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_program_writes_the_clipboard_with_osc_52_and_a_query_reads_nothing() {
    let mut world = World::start(one_terminal());
    world.open_desktop();
    output(&world, 1, b"\x1b]52;c;Y29w");
    output(&world, 2, b"aWVk\x07after");
    world.settle();
    assert_eq!(copied(&mut world).as_deref(), Some("copied"));
    assert_eq!(world.terminal_text("r1")[0], "after");

    world.clipboard.set_text("kept");
    output(&world, 3, b"\x1b]52;c;?\x07");
    world.settle();
    assert_eq!(copied(&mut world).as_deref(), Some("kept"));
    assert_eq!(
        inputs(&world),
        [],
        "the terminal answers no clipboard query"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_selection_stays_on_its_text_when_the_oldest_history_is_dropped() {
    let mut world = World::start(one_terminal());
    world.open_desktop();
    let line = |n: u32| format!("line-{n:07}-{}\r\n", "x".repeat(60));
    let fill = |from: u32, to: u32| (from..to).map(line).collect::<String>().into_bytes();
    let full = 8 * 1024 * 1024 / 70 + 10_000;
    for (seq, from) in (0..full).step_by(10_000).enumerate() {
        output(
            &world,
            seq as u32 + 1,
            &fill(from, (from + 10_000).min(full)),
        );
    }
    world.settle();
    drag(&mut world, (0, 10), (11, 10));
    assert_eq!(washes(&mut world), [(10, [0, 12])]);
    let selected = copied(&mut world).expect("the drag copies");
    output(&world, 10_000, &fill(full, full + 600));
    world.settle();
    wheel(&mut world, 600.0);
    let rows = world.terminal_text("r1");
    assert!(
        rows[10].starts_with(&selected),
        "the view is back on the selected row: {:?}",
        &rows[8..12]
    );
    let washed: Vec<&str> = washes(&mut world)
        .iter()
        .map(|(row, cols)| &rows[*row as usize][cols[0] as usize..cols[1] as usize])
        .collect();
    assert_eq!(
        washed,
        [selected.as_str()],
        "the wash stays on the text it selected"
    );
    assert!(world.runtime_is_at_rest());
}

fn triple_click(world: &mut World, col: u16, row: u16) {
    let at = cell(world, col, row);
    world.gesture(|app| {
        app.click_at(at);
        app.click_at(at);
        app.click_at(at);
    });
}

#[test]
fn dragging_or_triple_clicking_a_wrapped_line_copies_it_unwrapped_while_hard_breaks_stay() {
    let mut world = World::start(one_terminal());
    world.open_desktop();
    let (cols, rows) = world.terminal_size("r1");
    let cols_u = usize::from(cols);
    let url_head = "https://accounts.google.com/o/oauth2/v2/auth?token=";
    let url = format!("{url_head}{}", "x".repeat(cols_u * 2 + 12 - url_head.len()));
    let prose = format!("{} afterwrap", "w".repeat(cols_u - 1));
    let wide = format!("{}界hi", "g".repeat(cols_u - 1));
    let spaced_wide = format!("{} 界hi", "s".repeat(cols_u - 2));
    output(
        &world,
        1,
        format!("{url}\r\n{prose}\r\nhard one\r\nhard two\r\n{wide}\r\n{spaced_wide}\r\n")
            .as_bytes(),
    );
    world.settle();

    drag(&mut world, (0, 0), (11, 2));
    assert_eq!(copied(&mut world).as_deref(), Some(url.as_str()));

    drag(&mut world, (0, 3), (8, 4));
    assert_eq!(copied(&mut world).as_deref(), Some(prose.as_str()));

    drag(&mut world, (0, 5), (7, 6));
    assert_eq!(copied(&mut world).as_deref(), Some("hard one\nhard two"));

    drag(&mut world, (0, 7), (3, 8));
    assert_eq!(
        copied(&mut world).as_deref(),
        Some(wide.as_str()),
        "structural wide-character wrap spacer injects no space"
    );
    world.clipboard.set_text("sentinel");
    world.gesture(|app| app.press(copy_command_key()));
    assert_eq!(
        copied(&mut world).as_deref(),
        Some(wide.as_str()),
        "styled markdown copy omits the structural wide-character wrap spacer"
    );

    drag(&mut world, (0, 9), (3, 10));
    assert_eq!(
        copied(&mut world).as_deref(),
        Some(spaced_wide.as_str()),
        "typed space before a wrapped wide character is preserved"
    );
    world.clipboard.set_text("sentinel");
    world.gesture(|app| app.press(copy_command_key()));
    assert_eq!(
        copied(&mut world).as_deref(),
        Some(spaced_wide.as_str()),
        "styled markdown copy preserves a typed space before a wrapped wide character"
    );

    let full_url_washes = [
        (0, [0, u64::from(cols)]),
        (1, [0, u64::from(cols)]),
        (2, [0, u64::from(cols)]),
    ];
    for row in [0u16, 1, 2] {
        world.advance(std::time::Duration::from_secs(1));
        world.clipboard.set_text("sentinel");
        triple_click(&mut world, 5, row);
        assert_eq!(
            copied(&mut world).as_deref(),
            Some(url.as_str()),
            "triple-click row {row}"
        );
        assert_eq!(
            washes(&mut world),
            full_url_washes,
            "triple-click washes row {row}"
        );
    }

    world.advance(std::time::Duration::from_secs(1));
    world.clipboard.set_text("sentinel");
    triple_click(&mut world, 3, 4);
    assert_eq!(copied(&mut world).as_deref(), Some(prose.as_str()));
    assert_eq!(
        washes(&mut world),
        [(3, [0, u64::from(cols)]), (4, [0, u64::from(cols)])]
    );

    let pad: String = (0..rows - 10).map(|n| format!("pad-{n}\r\n")).collect();
    output(&world, 2, pad.as_bytes());
    world.settle();
    assert_eq!(
        world.terminal_text("r1")[0],
        &url[cols_u * 2..],
        "first two url rows scrolled into history"
    );
    world.advance(std::time::Duration::from_secs(1));
    world.clipboard.set_text("sentinel");
    triple_click(&mut world, 3, 0);
    assert_eq!(
        copied(&mut world).as_deref(),
        Some(url.as_str()),
        "triple-click on the last visible row copies the rows scrolled into history too"
    );
    assert_eq!(washes(&mut world), [(0, [0, u64::from(cols)])]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn dragging_backwards_across_wrapped_lines_and_reversing_direction_keeps_both_endpoints() {
    let mut world = World::start(one_terminal());
    world.open_desktop();
    let (cols, rows) = world.terminal_size("r1");
    let cols_u = usize::from(cols);
    let prefix = "https://login.example.test/auth?state=";
    let tail = "&end=ok";
    let tail_len = tail.len();
    let url = format!("{prefix}{}{tail}", "x".repeat(cols_u * 3 - prefix.len()));
    let last_col = (tail_len - 1) as u16;
    output(&world, 1, format!("alpha beta\r\n{url}\r\n").as_bytes());
    world.settle();

    drag(&mut world, (0, 0), (4, 0));
    let forward_word = copied(&mut world);
    let forward_word_washes = washes(&mut world);
    assert_eq!(forward_word.as_deref(), Some("alpha"));
    assert_eq!(forward_word_washes, [(0, [0, 5])]);

    world.clipboard.set_text("sentinel");
    drag(&mut world, (4, 0), (0, 0));
    assert_eq!(copied(&mut world), forward_word);
    assert_eq!(washes(&mut world), forward_word_washes);

    drag(&mut world, (0, 1), (last_col, 4));
    let forward_url = copied(&mut world);
    let forward_url_washes = washes(&mut world);
    assert_eq!(forward_url.as_deref(), Some(url.as_str()));
    assert_eq!(
        forward_url_washes,
        [
            (1, [0, u64::from(cols)]),
            (2, [0, u64::from(cols)]),
            (3, [0, u64::from(cols)]),
            (4, [0, u64::from(last_col) + 1]),
        ]
    );

    world.clipboard.set_text("sentinel");
    drag(&mut world, (last_col, 4), (0, 1));
    assert_eq!(copied(&mut world), forward_url);
    assert_eq!(washes(&mut world), forward_url_washes);

    let anchor = cell(&world, 4, 0);
    let left = cell(&world, 1, 0);
    let right = cell(&world, 7, 0);
    world.clipboard.set_text("sentinel");
    world.gesture(|app| {
        app.runtime.pointer_down(anchor.0, anchor.1);
        app.runtime.pointer_move(left.0, left.1);
    });
    assert_eq!(washes(&mut world), [(0, [1, 5])]);
    world.gesture(|app| {
        app.runtime.pointer_move(right.0, right.1);
    });
    assert_eq!(washes(&mut world), [(0, [4, 8])]);
    world.gesture(|app| {
        app.runtime.pointer_move(anchor.0, anchor.1);
    });
    assert_eq!(washes(&mut world), [(0, [4, 5])]);
    world.gesture(|app| {
        app.runtime.pointer_move(left.0, left.1);
        app.runtime.pointer_up(left.0, left.1);
    });
    assert_eq!(washes(&mut world), [(0, [1, 5])]);
    assert_eq!(copied(&mut world).as_deref(), Some("lpha"));

    let scroll_prefix = "https://login.example.test/scroll?state=";
    let scrolled_url = format!(
        "{scroll_prefix}{}{tail}",
        "y".repeat(cols_u * usize::from(rows + 3) - scroll_prefix.len())
    );
    output(
        &world,
        2,
        format!("Lead\r\n{scrolled_url}\r\nCode: ").as_bytes(),
    );
    world.settle();
    let tail_row = rows - 2;
    assert!(world.terminal_text("r1")[usize::from(tail_row)].ends_with(tail));
    let start = cell(&world, last_col, tail_row);
    let row_h = Metrics::of(FONT_SIZE).cell_h;
    world.clipboard.set_text("sentinel");
    world.gesture(|app| {
        app.runtime.pointer_move(start.0, start.1);
        app.runtime.pointer_down(start.0, start.1);
        app.runtime.pointer_move(start.0, start.1 - row_h);
    });
    world.gesture(|app| {
        app.runtime
            .wheel_event(WheelEvent::new(0.0, 5.0 * row_h).at(start.0, start.1 - row_h))
    });
    let top_row = world
        .terminal_text("r1")
        .iter()
        .position(|line| line.starts_with(scroll_prefix))
        .expect("scrolled back to the wrapped url prefix") as u16;
    let end = cell(&world, 0, top_row);
    world.gesture(|app| {
        app.runtime.pointer_move(end.0, end.1);
        app.runtime.pointer_up(end.0, end.1);
    });
    assert_eq!(copied(&mut world).as_deref(), Some(scrolled_url.as_str()));
    assert!(world.runtime_is_at_rest());
}
