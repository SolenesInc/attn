use crate::wire::mac;
use std::time::Duration;

use attn_protocol::{ProfileID, Session};
use attn_testkit::{Daemon, Target, World};
use rune::{Cursor, Mods, PhysicalInput};
use serde_json::{Value, json};

use super::terminal::{cell, inputs, one_terminal, output, pane, pointed, showing};

fn underlines(world: &mut World) -> Vec<(u64, [u64; 2])> {
    world.terminal_view("r1").expect("r1 is drawn")["overlays"]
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

fn hover(world: &mut World, col: u16, row: u16) {
    let at = cell(world, col, row);
    world.gesture(|app| app.runtime.pointer_move(at.0, at.1));
}

/// Holds ⌘ on macOS and Ctrl elsewhere, or lets go of every modifier.
fn accelerator(world: &mut World, held: bool) {
    let mods = Mods {
        logo: held && mac(),
        cmd: held,
        ctrl: held && !mac(),
        ..Mods::default()
    };
    world.gesture(|app| app.runtime.physical_input(PhysicalInput::Modifiers(mods)));
}

fn click(world: &mut World, col: u16, row: u16) {
    let at = cell(world, col, row);
    world.gesture(|app| {
        app.runtime.pointer_down(at.0, at.1);
        app.runtime.pointer_up(at.0, at.1);
    });
}

fn notice(world: &World) -> Option<String> {
    let node = world.screen().find(Target::key("notice.text"))?;
    node.name
}

fn asked_for(world: &World) -> Vec<Value> {
    (world.daemon.sent_of("file_open").iter())
        .map(|sent| sent["address"]["path"].clone())
        .collect()
}

/// The files that attn's editor tiles were docked for.
pub(super) fn edited(world: &World) -> Vec<Value> {
    (world.daemon.sent_of("desktop_dock_tile").iter())
        .filter(|sent| sent["tile_kind"] == "notebook")
        .map(|sent| serde_json::from_str(sent["tile_params"].as_str().unwrap()).unwrap())
        .collect()
}

fn opened(world: &mut World) -> Vec<String> {
    world.opened_links()
}

/// A terminal whose session works in `directory`, on a reachable outpost when `host` names
/// one.
pub(super) fn in_directory(directory: &str, host: Option<&str>) -> Daemon {
    Daemon::scripted().state(state_in(directory, host))
}

fn state_in(directory: &str, host: Option<&str>) -> attn_protocol::InitialStateMessage {
    let mut state = showing(
        vec![attn_protocol::DesktopPane {
            session_id: attn_protocol::SessionID::new("s1"),
            ..pane("t1", "r1")
        }],
        "daemon-1",
    );
    state.sessions = Some(vec![Session {
        id: attn_protocol::SessionID::new("s1"),
        directory: directory.into(),
        profile_id: ProfileID::new("work"),
        host: host.map(str::to_owned),
        ..Session::default()
    }]);
    state.outposts = Some(
        host.into_iter()
            .map(|id| attn_protocol::OutpostInfo {
                id: id.into(),
                name: id.into(),
                state: attn_protocol::OutpostState::Connected,
                reach: attn_protocol::OutpostReach::Reachable,
                ..attn_protocol::OutpostInfo::default()
            })
            .collect(),
    );
    state
}

#[test]
fn an_accelerated_click_opens_the_url_even_under_mouse_tracking_and_a_plain_click_does_not() {
    let mut world = World::start(one_terminal());
    world.open_desktop();
    output(&world, 1, b"see https://example.test/page. then\r\n");
    world.settle();

    click(&mut world, 10, 0);
    assert_eq!(opened(&mut world), Vec::<String>::new());
    world.advance(Duration::from_secs(1));

    hover(&mut world, 10, 0);
    assert_eq!(world.runtime().cursor(), Cursor::Text);
    accelerator(&mut world, true);
    assert_eq!(world.runtime().cursor(), Cursor::Pointer);
    click(&mut world, 10, 0);
    assert_eq!(opened(&mut world), ["https://example.test/page"]);

    accelerator(&mut world, false);
    assert_eq!(world.runtime().cursor(), Cursor::Text);

    output(&world, 2, b"\x1b[?1000h\x1b[?1006h");
    world.settle();
    click(&mut world, 30, 0);
    assert_eq!(
        inputs(&world),
        [pointed("\x1b[<0;31;1M"), pointed("\x1b[<0;31;1m")]
    );

    accelerator(&mut world, true);
    click(&mut world, 10, 0);
    assert_eq!(opened(&mut world), ["https://example.test/page"]);
    assert_eq!(inputs(&world).len(), 2, "the program heard nothing more");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_osc_8_hyperlink_underlines_its_whole_label_and_opens_its_hidden_uri() {
    let mut world = World::start(one_terminal());
    world.open_desktop();
    output(
        &world,
        1,
        b"go \x1b]8;;https://hidden.test/a\x1b\\read the docs\x1b]8;;\x1b\\ now\r\n",
    );
    world.settle();

    hover(&mut world, 9, 0);
    assert_eq!(underlines(&mut world), [(0, [3, 16])]);
    accelerator(&mut world, true);
    click(&mut world, 4, 0);
    assert_eq!(opened(&mut world), ["https://hidden.test/a"]);

    output(
        &world,
        2,
        b"\x1b]8;;smb://share.test/x\x1b\\share\x1b]8;;\x1b\\\r\n",
    );
    world.settle();
    world.advance(Duration::from_secs(1));
    click(&mut world, 2, 1);
    assert_eq!(
        opened(&mut world),
        Vec::<String>::new(),
        "only web, mail and phone links open"
    );

    output(
        &world,
        3,
        b"\x1b]8;;tel:+15550100\x1b\\call\x1b]8;;\x1b\\\r\n",
    );
    world.settle();
    world.advance(Duration::from_secs(1));
    click(&mut world, 2, 2);
    assert_eq!(opened(&mut world), ["tel:+15550100"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_artifact_link_opens_the_artifact_from_the_apps_daemon_in_its_state() {
    let mut world = World::start(one_terminal());
    world.open_desktop();
    output(&world, 1, b"see (attn://artifact/art-ar7p3x#row) now\r\n");
    world.settle();

    hover(&mut world, 10, 0);
    assert_eq!(underlines(&mut world), [(0, [5, 35])]);
    accelerator(&mut world, true);
    click(&mut world, 10, 0);
    let port = world.daemon.address().port();
    assert_eq!(
        opened(&mut world),
        [format!("http://attn.art-ar7p3x.localhost:{port}/#row")]
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_path_that_exists_under_the_sessions_directory_opens_and_one_that_does_not_is_no_link() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/main.go"), "").unwrap();
    std::fs::write(dir.path().join("my notes.md"), "").unwrap();
    let root = dir.path().to_str().unwrap();
    let mut world = World::start(in_directory(root, None));
    world.open_desktop();
    output(&world, 1, b"(src/main.go:12:3), src/gone.go\r\n");
    world.settle();

    hover(&mut world, 5, 0);
    assert_eq!(underlines(&mut world), [(0, [1, 17])]);
    hover(&mut world, 25, 0);
    assert_eq!(underlines(&mut world), [], "no such file");
    std::fs::write(dir.path().join("src/gone.go"), "").unwrap();
    output(&world, 2, b"\r\n");
    world.settle();
    assert_eq!(
        underlines(&mut world),
        [(0, [20, 31])],
        "a file made after it was printed links once the screen draws again"
    );

    accelerator(&mut world, true);
    click(&mut world, 5, 0);
    assert_eq!(
        edited(&world),
        [json!({"root": format!("{root}/src"), "path": "main.go"})]
    );
    assert!(opened(&mut world).is_empty());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn with_the_editor_run_in_a_terminal_open_in_editor_and_a_click_on_a_text_file_start_it_beside_yours()
 {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("it's.ts"), "const a = 1;\n").unwrap();
    std::fs::write(dir.path().join("logo.png"), b"\x89PNG\r\n\x1a\n\0\0").unwrap();
    std::fs::write(dir.path().join("plan.md"), "").unwrap();
    let root = dir.path().to_str().unwrap().to_owned();
    let mut state = state_in(&root, None);
    state.settings = Some(
        [
            ("editor_executable".to_owned(), "nvim".to_owned()),
            ("editor_in_terminal_enabled".to_owned(), "true".to_owned()),
        ]
        .into(),
    );
    let daemon = super::palette::daemon(state, Vec::new());
    daemon.on(
        "spawn_session",
        |r| json!({"event": "spawn_result", "id": r["id"], "success": true}),
    );
    daemon.on_file_open(|at| {
        std::fs::read(at["path"]["path"].as_str().unwrap()).map_err(|why| why.to_string())
    });
    let mut world = World::start(daemon);
    world.open_desktop();
    output(&world, 1, b"it's.ts:42 logo.png plan.md\r\n");
    world.settle();

    super::palette::run_command(&mut world, "Open in editor");
    accelerator(&mut world, true);
    click(&mut world, 1, 0);
    click(&mut world, 22, 0);
    click(&mut world, 13, 0);
    accelerator(&mut world, false);

    let spawned: Vec<(Value, Value, Value, Value)> = world
        .daemon
        .sent_of("spawn_session")
        .into_iter()
        .map(|r| {
            (
                r["agent"].clone(),
                r["cwd"].clone(),
                r["command"].clone(),
                r["placement"].clone(),
            )
        })
        .collect();
    let beside = json!({"desktop_id": "d1", "anchor_pane_id": "t1", "direction": "vertical"});
    assert_eq!(
        spawned,
        [
            "nvim .".to_owned(),
            format!("nvim +42 '{root}/it'\\''s.ts'")
        ]
        .map(|command| (json!("shell"), json!(root), json!(command), beside.clone()))
    );
    assert!(
        world.screen().find(Target::key("gallery")).is_some(),
        "a picture opens in the gallery"
    );
    assert!(opened(&mut world).is_empty());
    assert_eq!(
        world.daemon.sent_of("open_markdown")[0]["path"],
        json!(format!("{root}/plan.md"))
    );
    assert_eq!(world.editor_launches(), []);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_editor_setting_that_names_no_program_never_types_the_clicked_file_as_the_command() {
    for setting in ["", "$EDITOR"] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("deploy.sh"), "#!/bin/sh\n").unwrap();
        let root = dir.path().to_str().unwrap().to_owned();
        let mut state = state_in(&root, None);
        state.settings = Some(
            [
                ("editor_executable".to_owned(), setting.to_owned()),
                ("editor_in_terminal_enabled".to_owned(), "true".to_owned()),
            ]
            .into(),
        );
        let daemon = super::palette::daemon(state, Vec::new());
        daemon.on(
            "spawn_session",
            |r| json!({"event": "spawn_result", "id": r["id"], "success": true}),
        );
        let mut world = World::start(daemon);
        world.open_desktop();
        output(&world, 1, b"deploy.sh\r\n");
        world.settle();

        accelerator(&mut world, true);
        click(&mut world, 1, 0);

        assert_eq!(
            world.daemon.sent_of("spawn_session")[0]["command"],
            json!(format!(
                "sh -c 'exec ${{EDITOR:-${{VISUAL:?EDITOR (or VISUAL) is not set}}}} \"$@\"' sh {root}/deploy.sh"
            ))
        );
        assert!(world.runtime_is_at_rest());
    }
}

#[test]
fn a_markdown_link_opens_in_a_tile_for_the_terminals_agent_and_says_why_when_the_daemon_cannot() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("my notes.md"), "").unwrap();
    std::fs::write(dir.path().join("plan.md"), "").unwrap();
    let root = dir.path().to_str().unwrap().to_owned();
    let daemon = in_directory(&root, None);
    daemon.on("open_markdown", |r| {
        let found = r["path"]
            .as_str()
            .is_some_and(|p| p.ends_with("my notes.md"));
        json!({
            "event": "open_markdown_result",
            "request_id": r["request_id"],
            "success": found,
            "path": r["path"],
            "desktop_id": found.then_some("d1"),
            "tile_id": found.then_some("tile-opened"),
            "error": (!found).then_some("no desktop to show it on"),
        })
    });
    daemon.on("desktop_show_leaf", |r| {
        json!({"event": "desktop_show_leaf_result", "request_id": r["request_id"], "success": true})
    });
    let mut world = World::start(daemon);
    world.open_desktop();
    output(
        &world,
        1,
        format!(
            "\x1b]8;;file://{root}/my%20notes.md\x1b\\notes\x1b]8;;\x1b\\ plan.md \
             \x1b]8;;my%20notes.md#intro\x1b\\beside\x1b]8;;\x1b\\\r\n"
        )
        .as_bytes(),
    );
    world.settle();

    accelerator(&mut world, true);
    click(&mut world, 1, 0);
    let asked: Vec<Value> = world.daemon.sent_of("open_markdown");
    assert_eq!(
        (&asked[0]["path"], &asked[0]["session_id"]),
        (&json!(format!("{root}/my notes.md")), &json!("s1"))
    );
    assert_eq!(
        world.daemon.sent_of("desktop_show_leaf")[0]["leaf_id"],
        "tile-opened"
    );
    assert_eq!(opened(&mut world), Vec::<String>::new());

    click(&mut world, 8, 0);
    assert_eq!(
        world.daemon.sent_of("open_markdown")[1]["path"],
        json!(format!("{root}/plan.md"))
    );
    assert_eq!(opened(&mut world), Vec::<String>::new());
    assert_eq!(
        notice(&world),
        Some(format!(
            "Could not open {root}/plan.md: no desktop to show it on"
        ))
    );

    click(&mut world, 16, 0);
    assert_eq!(
        world.daemon.sent_of("open_markdown")[2]["path"],
        json!(format!("{root}/my notes.md")),
        "a hyperlink with no scheme names a file beside the session"
    );
    assert_eq!(opened(&mut world), Vec::<String>::new());
    world.advance(Duration::from_secs(6));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_outpost_sessions_paths_and_urls_underline_and_a_click_opens_the_file_on_the_outpost() {
    let mut world = World::start(in_directory("/srv/app", Some("box")));
    world.open_desktop();
    output(&world, 1, b"src/main.go:12:3 https://example.test\r\n");
    world.settle();

    hover(&mut world, 2, 0);
    assert_eq!(underlines(&mut world), [(0, [0, 16])]);
    hover(&mut world, 20, 0);
    assert_eq!(underlines(&mut world), [(0, [17, 37])]);
    accelerator(&mut world, true);
    click(&mut world, 2, 0);
    accelerator(&mut world, false);
    assert_eq!(opened(&mut world), Vec::<String>::new());
    assert_eq!(
        asked_for(&world),
        [json!({"path": "/srv/app/src/main.go", "host": "box"})]
    );
    assert_eq!(
        edited(&world),
        [json!({"host": "box", "root": "/srv/app/src", "path": "main.go"})]
    );

    output(
        &world,
        2,
        b"\x1b]8;;file:///etc/hosts\x1b\\hosts\x1b]8;;\x1b\\ file:///etc/passwd\r\n",
    );
    world.settle();
    accelerator(&mut world, true);
    click(&mut world, 1, 1);
    click(&mut world, 10, 1);
    accelerator(&mut world, false);
    assert_eq!(opened(&mut world), Vec::<String>::new());
    assert_eq!(
        asked_for(&world)[1..],
        [
            json!({"path": "/etc/hosts", "host": "box"}),
            json!({"path": "/etc/passwd", "host": "box"}),
        ]
    );
    world.advance(Duration::from_secs(6));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_click_on_a_wrapped_or_home_relative_path_on_a_home_elsewhere_opens_the_file_that_machine_has()
{
    let mut world = World::start(in_directory("/srv/app", None).relaying_to("mac", "oma"));
    world.open_desktop();
    output(
        &world,
        1,
        b"Read(/srv/app/AGENTS.md) ~/notes/plan.md
",
    );
    world.settle();

    accelerator(&mut world, true);
    click(&mut world, 2, 0);
    click(&mut world, 30, 0);
    accelerator(&mut world, false);
    assert_eq!(
        asked_for(&world),
        [
            json!({"path": "/srv/app/AGENTS.md"}),
            json!({"path": "~/notes/plan.md"}),
        ]
    );
    assert_eq!(world.daemon.sent_of("open_markdown").len(), 2);
    assert_eq!(opened(&mut world), Vec::<String>::new());
    world.advance(Duration::from_secs(6));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn with_the_home_on_another_machine_a_markdown_link_in_a_terminal_on_this_one_opens_from_this_one()
{
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("plan.md"), "").unwrap();
    let root = dir.path().to_str().unwrap().to_owned();
    let daemon = in_directory(&root, Some("mac")).relaying_to("mac", "oma");
    daemon.on("open_markdown", |r| {
        json!({
            "event": "open_markdown_result",
            "request_id": r["request_id"],
            "success": false,
            "path": r["path"],
            "error": "no desktop to show it on",
        })
    });
    let machine = Daemon::of_this_machine(&daemon).state(attn_protocol::InitialStateMessage {
        protocol_version: Some(attn_protocol::PROTOCOL_VERSION.into()),
        daemon_instance_id: Some("mac-daemon".into()),
        ..attn_protocol::InitialStateMessage::new()
    });
    let mut world = World::start_relaying(daemon, machine, attn_testkit::VIEWPORT);
    world.open_desktop();
    world
        .machine
        .as_ref()
        .unwrap()
        .emit_frame(super::terminal::output_frame(1, b"plan.md\r\n"));
    world.settle();

    accelerator(&mut world, true);
    click(&mut world, 2, 0);
    accelerator(&mut world, false);
    let asked = &world.daemon.sent_of("open_markdown")[0];
    assert_eq!(
        (&asked["path"], &asked["host"]),
        (&json!(format!("{root}/plan.md")), &json!("mac"))
    );
    assert_eq!(opened(&mut world), Vec::<String>::new());
    assert_eq!(
        notice(&world),
        Some(format!(
            "Could not open {root}/plan.md: no desktop to show it on"
        ))
    );
    world.advance(Duration::from_secs(6));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_long_wrapped_url_underlines_every_row_and_opens_whole_from_any_row() {
    let mut world = World::start(one_terminal());
    world.open_desktop();
    let (cols, rows) = world.terminal_size("r1");
    assert!(rows >= 15, "viewport holds the 11-row wrapped url: {rows}");
    let prefix = "https://accounts.google.com/o/oauth2/v2/auth?client_id=1071006060591&redirect_uri=http%3A%2F%2Flocalhost%3A51121%2Foauth&scope=";
    let tail = "&state=ok1";
    let target_len = usize::from(cols) * 10 + 10;
    let pad = target_len - prefix.len() - tail.len();
    let url = format!("{prefix}{}{tail}", "a".repeat(pad));
    output(&world, 1, format!("Open:\r\n{url}\r\nDone\r\n").as_bytes());
    world.settle();

    let mut expected: Vec<(u64, [u64; 2])> =
        (1u64..=10).map(|row| (row, [0, u64::from(cols)])).collect();
    expected.push((11, [0, 10]));

    click(&mut world, 5, 1);
    click(&mut world, 5, 11);
    assert_eq!(
        opened(&mut world),
        Vec::<String>::new(),
        "a plain click opens nothing"
    );

    for row in [1u16, 6, 11] {
        world.advance(Duration::from_secs(1));
        hover(&mut world, 5, row);
        assert_eq!(underlines(&mut world), expected, "hovering row {row}");
        accelerator(&mut world, true);
        assert_eq!(world.runtime().cursor(), Cursor::Pointer);
        click(&mut world, 5, row);
        assert_eq!(opened(&mut world), [url.as_str()], "clicking row {row}");
        accelerator(&mut world, false);
    }

    let wide_prefix = "https://example.test/";
    let wide_url = format!(
        "{wide_prefix}{}界hi",
        "z".repeat(usize::from(cols) - 1 - wide_prefix.len())
    );
    output(&world, 2, format!("{wide_url}\r\n").as_bytes());
    world.settle();
    world.advance(Duration::from_secs(1));
    hover(&mut world, 5, 13);
    assert_eq!(
        underlines(&mut world),
        [(13, [0, u64::from(cols)]), (14, [0, 4])],
        "a wide character wrapping at the last column keeps the url unbroken"
    );
    accelerator(&mut world, true);
    click(&mut world, 1, 14);
    assert_eq!(opened(&mut world), [wide_url.as_str()]);
    accelerator(&mut world, false);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_wrapped_url_partially_outside_the_viewport_underlines_visible_rows_and_opens_whole() {
    let mut world = World::start(one_terminal());
    world.open_desktop();
    let (cols, rows) = world.terminal_size("r1");
    assert!(rows >= 12, "viewport tall enough to split the url: {rows}");
    let prefix = "https://accounts.google.com/o/oauth2/v2/auth?code_challenge=";
    let tail = "&state=done1";
    let target_len = usize::from(cols) * 9 + 12;
    let pad = target_len - prefix.len() - tail.len();
    let url = format!("{prefix}{}{tail}", "b".repeat(pad));

    let mut stream = String::new();
    for n in 0..rows {
        stream.push_str(&format!("before-{n}\r\n"));
    }
    stream.push_str(&url);
    stream.push_str("\r\n");
    for n in 0..(rows - 6) {
        stream.push_str(&format!("after-{n}\r\n"));
    }
    output(&world, 1, stream.as_bytes());
    world.settle();

    assert_eq!(
        world.terminal_text("r1")[4],
        &url[usize::from(cols) * 9..],
        "first 5 url rows scrolled above view_top, last 5 sit at viewport rows 0..5"
    );
    let visible_tail: Vec<(u64, [u64; 2])> = (0u64..4)
        .map(|row| (row, [0, u64::from(cols)]))
        .chain([(4, [0, 12])])
        .collect();
    for row in [0u16, 4] {
        world.advance(Duration::from_secs(1));
        hover(&mut world, 5, row);
        assert_eq!(
            underlines(&mut world),
            visible_tail,
            "prefix in scrollback, hover row {row}"
        );
        accelerator(&mut world, true);
        click(&mut world, 5, row);
        assert_eq!(
            opened(&mut world),
            [url.as_str()],
            "prefix in scrollback, click row {row}"
        );
        accelerator(&mut world, false);
    }

    super::terminal_view::wheel(&mut world, f32::from(rows));
    assert_eq!(
        underlines(&mut world),
        [],
        "scrolling moves the hovered cell off the link"
    );
    let first_visible = rows - 5;
    assert!(
        world.terminal_text("r1")[usize::from(first_visible)].starts_with(prefix),
        "scrolled back so first 5 url rows sit at the bottom and tail extends below the viewport"
    );
    let visible_head: Vec<(u64, [u64; 2])> = (u64::from(first_visible)..u64::from(rows))
        .map(|row| (row, [0, u64::from(cols)]))
        .collect();
    for row in [first_visible, rows - 1] {
        world.advance(Duration::from_secs(1));
        hover(&mut world, 5, row);
        assert_eq!(
            underlines(&mut world),
            visible_head,
            "tail below viewport, hover row {row}"
        );
        accelerator(&mut world, true);
        click(&mut world, 5, row);
        assert_eq!(
            opened(&mut world),
            [url.as_str()],
            "tail below viewport, click row {row}"
        );
        accelerator(&mut world, false);
    }
    assert!(world.runtime_is_at_rest());
}
