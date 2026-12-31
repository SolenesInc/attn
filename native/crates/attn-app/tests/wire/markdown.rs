use super::terminal_blocks::pick;
use super::terminal_view::copied;
use attn_protocol::{
    Desktop, DesktopPane, DesktopTileContentMessage, InitialStateMessage,
    OpenMarkdownResultMessage, OutpostInfo, Profile, ProfileArrangementChangedMessage, ProfileID,
    Session,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World};

use serde_json::json;

const DESKTOP: &str = "work/desktop_1";
const PLAN: &str = "/work/a/plan.md";

pub(super) fn document_tile(id: &str, path: &str) -> serde_json::Value {
    json!({
        "type": "tile",
        "tile_id": id,
        "tile_kind": "markdown",
        "tile_params": json!({ "path": path }).to_string(),
    })
}

fn start() -> World {
    start_with(row(vec![pane("a"), document_tile("m", PLAN)]))
}

fn start_with(tree: serde_json::Value) -> World {
    start_with_state(tree, InitialStateMessage::new())
}

pub(super) fn start_with_state(tree: serde_json::Value, extra: InitialStateMessage) -> World {
    start_from(Daemon::scripted(), tree, extra)
}

fn start_from(daemon: Daemon, tree: serde_json::Value, extra: InitialStateMessage) -> World {
    let daemon = daemon.state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        }]),
        sessions: Some(vec![Session {
            id: attn_protocol::SessionID::new("s-a"),
            label: "Agent a".into(),
            directory: "/work/a".into(),
            profile_id: ProfileID::new("work"),
            ..Session::default()
        }]),
        desktops: Some(vec![desktop(tree, 1)]),
        ..extra
    });
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    world
}

pub(super) fn desktop(tree: serde_json::Value, revision: i64) -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: ProfileID::new("work"),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: tree.to_string(),
        active_pane_id: "a".into(),
        panes: vec![DesktopPane {
            desktop_id: DESKTOP.into(),
            pane_id: "a".into(),
            runtime_id: attn_protocol::TerminalID::new("r-a"),
            session_id: attn_protocol::SessionID::new("s-a"),
            kind: attn_protocol::LayoutPaneKind::Agent,
            ..DesktopPane::default()
        }],
        revision,
        ..Desktop::default()
    }
}

fn arrange(world: &mut World, tree: serde_json::Value, revision: i64) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        },
        desktops: vec![desktop(tree, revision)],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

pub(super) fn content(text: &str) -> DesktopTileContentMessage {
    DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: PLAN.into(),
        content: text.into(),
        ..DesktopTileContentMessage::new()
    }
}

/// The text the document tile shows, as assistive tech reads it, in reading order.
fn shown(world: &World) -> Vec<String> {
    world
        .screen()
        .descendants(Target::key("tile.m"))
        .into_iter()
        .filter_map(|n| n.name.or(n.value))
        .collect()
}

#[test]
fn a_document_tile_renders_what_the_daemon_sends_and_follows_each_change() {
    let mut world = start();
    assert!(
        shown(&world).iter().any(|t| t == "Loading…"),
        "{:?}",
        shown(&world)
    );

    world.daemon.emit(content("# Plan\n\nFirst step."));
    world.settle();
    let first = shown(&world);
    assert!(first.iter().any(|t| t == "Plan"), "{first:?}");
    assert!(first.iter().any(|t| t == "First step."), "{first:?}");
    assert!(!first.iter().any(|t| t == "Loading…"), "{first:?}");
    let document = world.screen().get(Target::key("tile.m.document"));
    assert_eq!(
        (document.role.as_str(), document.name.as_deref()),
        ("document", Some("Plan"))
    );

    world
        .daemon
        .emit(content("# Plan\n\nAn edit the next one replaces."));
    world.daemon.emit(content("# Plan\n\nSecond step."));
    world.settle();
    let second = shown(&world);
    assert!(second.iter().any(|t| t == "Second step."), "{second:?}");
    assert!(!second.iter().any(|t| t == "First step."), "{second:?}");
    assert!(world.runtime_is_at_rest());
}

/// Lets the pointer's tooltip and any notice run their course.
fn rest(world: &mut World) {
    world.advance(std::time::Duration::from_secs(7));
    assert!(world.runtime_is_at_rest());
}

fn notice(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("notice.text"))
        .and_then(|n| n.name)
}

#[test]
fn a_documents_links_each_open_and_a_script_is_shown_in_its_folder_and_never_run() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::create_dir_all(root.join("scripts")).unwrap();
    std::fs::write(root.join("docs/setup.md"), "# Setup").unwrap();
    std::fs::write(root.join("docs/notes.txt"), "Notes").unwrap();
    std::fs::write(root.join("scripts/setup.command"), "rm -rf ~").unwrap();
    let readme = root.join("README.md").to_string_lossy().into_owned();
    let mut world = start();
    world.daemon.emit(DesktopTileContentMessage {
        path: readme,
        ..content(
            "[guide](docs/setup.md) [notes](docs/notes.txt) [site](https://example.test/docs) \
             [run](scripts/setup.command) [script](javascript:alert(1)) [gone](docs/gone.txt)",
        )
    });
    world.settle();

    world.gesture(|app| app.click(Target::key("docs/setup.md")));
    let opened_md = world.daemon.sent_of("open_markdown");
    assert_eq!(opened_md.len(), 1, "{opened_md:?}");
    assert_eq!(
        opened_md[0]["path"].as_str(),
        Some(format!("{}/docs/setup.md", root.display()).as_str())
    );
    world.gesture(|app| app.click(Target::key("docs/notes.txt")));
    world.gesture(|app| app.click(Target::key("https://example.test/docs")));
    assert_eq!(
        world.opened_links(),
        ["https://example.test/docs".to_owned()]
    );
    let editor: serde_json::Value = serde_json::from_str(
        world.daemon.sent_of("desktop_dock_tile")[0]["tile_params"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        editor,
        json!({"root": format!("{}/docs", root.display()), "path": "notes.txt"}),
        "text opens in attn's editor"
    );

    let [x, y, w, h] = world
        .screen()
        .bounds(Target::key("scripts/setup.command"))
        .unwrap();
    world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
    world.advance(std::time::Duration::from_secs(2));
    let script = format!("{}/scripts/setup.command", root.display());
    assert!(
        world
            .screen()
            .find(Target::role("tooltip").name(script.clone()))
            .is_some(),
        "{script}:\n{}",
        world.screen()
    );
    world.gesture(|app| app.click(Target::key("javascript:alert(1)")));
    assert_eq!(notice(&world), None);
    world.gesture(|app| app.click(Target::key("scripts/setup.command")));
    assert!(world.opened_links().is_empty(), "attn never runs a script");
    assert_eq!(world.revealed_paths(), [script]);

    world
        .daemon
        .on_file_open(|_| Err("no such file or directory".into()));
    world.gesture(|app| app.click(Target::key("docs/gone.txt")));
    assert!(world.opened_links().is_empty());
    let gone = root.join("docs/gone.txt");
    assert!(
        notice(&world)
            .is_some_and(|n| n.starts_with(&format!("Could not open {}: ", gone.display()))),
        "{:?}",
        notice(&world)
    );
    rest(&mut world);
}

/// The open context menu's link items, as `(title, enabled)`.
pub(crate) fn link_menu(world: &World) -> Vec<(String, bool)> {
    let menu = world.runtime().popup_menu().expect("a menu is open");
    ["open", "open-default", "open-tile", "copy"]
        .into_iter()
        .filter_map(|id| menu.find(id))
        .map(|item| (item.title().to_owned(), item.is_enabled()))
        .collect()
}

#[test]
fn a_fragment_link_brings_its_heading_to_the_top_and_repeated_headings_count_up() {
    let mut world = start();
    let filler = "A paragraph that takes room.\n\n".repeat(40);
    world.daemon.emit(content(&format!(
        "[Jump](#setup-1)\n\n## ![logo](logo.png) Setup\n\n{filler}## Setup\n\n{filler}"
    )));
    world.settle();
    let scroll_key = "notebook.tile.m.scroll";
    assert_eq!(world.screen().scrolled(Target::key(scroll_key)), Some(0.0));

    world.gesture(|app| app.click(Target::key("#setup-1")));
    world.settle();
    let screen = world.screen();
    let view = screen.bounds(Target::key(scroll_key)).unwrap();
    let second_heading = "notebook.tile.m.editor.line.84";
    let heading = screen
        .bounds(Target::key(second_heading))
        .unwrap_or_else(|| panic!("expected {second_heading} on screen:\n{screen}"));
    assert!(screen.scrolled(Target::key(scroll_key)).unwrap() > 1000.0);
    assert!(
        (heading[1] - view[1]).abs() < 2.0,
        "{heading:?} in {view:?}"
    );
    assert!(world.opened_links().is_empty());
    rest(&mut world);
}

#[test]
fn a_link_in_a_document_on_an_outpost_opens_its_markdown_there_and_says_why_it_could_not() {
    let mut opened_for_a = document_tile("m", "/far/notes.md");
    opened_for_a["tile_session_id"] = json!("s-a");
    let mut world = start_with_state(
        row(vec![pane("a"), opened_for_a]),
        InitialStateMessage {
            outposts: Some(vec![OutpostInfo {
                id: "host-1".into(),
                name: "far".into(),
                destination: "far".into(),
                ..OutpostInfo::default()
            }]),
            ..InitialStateMessage::new()
        },
    );
    let reachable = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let reached = reachable.clone();
    world.daemon.on_file_open(move |_| {
        if reached.load(std::sync::atomic::Ordering::Relaxed) {
            Ok(Vec::new())
        } else {
            Err("far is unreachable; this needs it now".into())
        }
    });
    world.daemon.emit(DesktopTileContentMessage {
        host: Some("host-1".into()),
        path: "/far/notes.md".into(),
        ..content("[next](/far/next.md) [log](/far/run.log)")
    });
    world.settle();

    world.gesture(|app| app.click(Target::key("/far/run.log")));
    assert_eq!(
        super::terminal_links::edited(&world),
        [json!({"host": "host-1", "root": "/far", "path": "run.log"})]
    );
    assert!(world.daemon.sent_of("open_markdown").is_empty());

    world.gesture(|app| app.click(Target::key("/far/next.md")));
    let sent = world.daemon.sent_of("open_markdown");
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (&sent[0]["path"], &sent[0]["host"], &sent[0]["session_id"]),
        (&json!("/far/next.md"), &json!("host-1"), &json!("s-a"))
    );

    reachable.store(false, std::sync::atomic::Ordering::Relaxed);
    world.gesture(|app| app.click(Target::key("/far/next.md")));
    assert_eq!(
        notice(&world).as_deref(),
        Some("Could not open /far/next.md from far: far is unreachable; this needs it now")
    );
    assert!(world.opened_links().is_empty());
    rest(&mut world);
}

#[test]
fn a_link_in_a_document_of_a_home_on_another_machine_opens_its_markdown_there_not_the_file_here() {
    let here = tempfile::tempdir().unwrap();
    let next = here.path().join("next.md");
    std::fs::write(&next, "# on this machine").unwrap();
    let next = next.to_str().unwrap().to_owned();
    let mut world = start_from(
        Daemon::scripted().relaying_to("mac", "oma"),
        row(vec![pane("a"), document_tile("m", "/notes.md")]),
        InitialStateMessage {
            outposts: Some(vec![OutpostInfo {
                id: "mac".into(),
                name: "mac".into(),
                destination: "mac".into(),
                ..OutpostInfo::default()
            }]),
            ..InitialStateMessage::new()
        },
    );
    world.daemon.on("open_markdown", |r| {
        serde_json::to_value(OpenMarkdownResultMessage {
            request_id: r["request_id"].as_str().map(str::to_owned),
            path: r["path"].as_str().unwrap_or_default().into(),
            success: true,
            ..OpenMarkdownResultMessage::new()
        })
        .unwrap()
    });
    world.daemon.emit(DesktopTileContentMessage {
        path: "/notes.md".into(),
        ..content(&format!("[next]({next})"))
    });
    world.settle();

    world.gesture(|app| app.click(Target::key(next.as_str())));
    let sent = world.daemon.sent_of("open_markdown");
    assert_eq!(
        sent.iter()
            .map(|s| (s["path"].clone(), s["host"].clone()))
            .collect::<Vec<_>>(),
        [(json!(next), serde_json::Value::Null)]
    );
    assert!(world.opened_links().is_empty());
    rest(&mut world);
}

fn png(base64: &str) -> Vec<u8> {
    use base64::Engine;
    (base64::engine::general_purpose::STANDARD.decode(base64)).expect("a picture in base64")
}

/// A 4×3 red PNG.
const RED: &str = "iVBORw0KGgoAAAANSUhEUgAAAAQAAAADCAYAAAC09K7GAAAAEklEQVR4nGP4z8DwHxkzEBQAAGHtF+mRbBMEAAAAAElFTkSuQmCC";

#[test]
fn a_documents_local_images_show_through_the_daemon_and_open_larger() {
    let mut world = start();
    world
        .daemon
        .on_file_open(|at| match at["path"]["path"].as_str() {
            Some("/work/a/img/chart.png") => Ok(png(RED)),
            _ => Err("no such file".to_owned()),
        });
    world.daemon.emit(content(
        "![chart](img/chart.png)\n\n![gone](img/gone.png)\n\n![script](run.command)\n\n\
         ![remote](https://example.test/x.png)",
    ));
    world.settle();

    let mut read: Vec<String> = world
        .daemon
        .sent_of("file_open")
        .iter()
        .map(|r| {
            r["address"]["path"]["path"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    read.sort();
    assert_eq!(read, ["/work/a/img/chart.png", "/work/a/img/gone.png"]);
    let pictures: Vec<_> = world
        .screen()
        .descendants(Target::key("tile.m.document"))
        .into_iter()
        .filter(|n| n.role == "image")
        .map(|n| n.name.unwrap_or_default())
        .collect();
    assert_eq!(pictures, ["chart"]);
    let shown = shown(&world);
    for words in [
        "[missing image: gone]",
        "[blocked image: script]",
        "[blocked image: remote]",
    ] {
        assert!(shown.iter().any(|t| t == words), "{words}: {shown:?}");
    }

    world.gesture(|app| app.click(Target::role("image").name("chart")));
    let preview = world.screen().get(Target::key("image-preview.picture"));
    assert_eq!(preview.name.as_deref(), Some("chart"));

    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        })
    });
    assert!(
        world
            .screen()
            .find(Target::key("image-preview.picture"))
            .is_none()
    );

    world.gesture(|app| app.click(Target::role("button").name("Edit image")));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("image-preview.picture"))
            .is_none()
    );
    let editing = self::shown(&world);
    assert!(
        editing.iter().any(|t| t == "![chart](img/chart.png)"),
        "Edit image reveals raw markdown source: {editing:?}"
    );

    world.daemon.emit(content("# No pictures now"));
    world.settle();
    assert_eq!(world.daemon.sent_of("file_open").len(), 2);
    rest(&mut world);
}

#[test]
fn a_picture_wider_than_its_tile_fills_the_column_the_tile_grows_to() {
    let mut world = start();
    world
        .daemon
        .on_file_open(|_| Ok(include_bytes!("../fixtures/wide-strip.png").to_vec()));
    world.daemon.emit(content("![strip](strip.png)"));
    world.settle();
    for window in [1600.0, 4400.0] {
        world.resize((window, 900.0));
        world.settle();
        let screen = world.screen();
        let [_, _, tile, _] = screen.bounds(Target::key("tile.m")).unwrap();
        let [_, _, picture, _] = screen.bounds(Target::role("image").name("strip")).unwrap();
        assert!(
            picture > 0.9 * tile,
            "the picture is {picture} wide in a tile of {tile}"
        );
    }
    rest(&mut world);
}

/// Waits until `shown` holds of what the document's picture `name` draws.
fn picture_when(world: &mut World, name: &str, shown: impl Fn(&rune::Pixels) -> bool) {
    world.settle();
    let key = (world.screen().find(Target::role("image").name(name)))
        .and_then(|picture| picture.key)
        .expect("the document shows a picture");
    world.pixels_when(&key, shown);
}

fn mostly(pixels: &rune::Pixels, channel: usize) -> bool {
    let (width, height) = pixels.size();
    let rgba = pixels.rgba();
    let middle = ((height / 2 * width + width / 2) * 4) as usize;
    rgba[middle + channel] > 200
}

#[test]
fn an_animated_picture_plays_in_its_document() {
    let mut world = start();
    let clip = super::asks::clip(&[[255, 0, 0], [0, 0, 255]], 40, 30);
    world.daemon.on_file_open(move |_| Ok(clip.clone()));
    world.daemon.emit(content("![clip](clip.gif)"));
    picture_when(&mut world, "clip", |drawn| mostly(drawn, 0));
    world.advance(std::time::Duration::from_millis(150));
    picture_when(&mut world, "clip", |drawn| mostly(drawn, 2));
}

/// An 8×2 green PNG.
const GREEN: &str = "iVBORw0KGgoAAAANSUhEUgAAAAgAAAACCAIAAADq9gq6AAAAEElEQVR4nGNg+M+AHeGSAACOsQ/xb1SVcwAAAABJRU5ErkJggg==";

#[test]
fn an_edited_or_reopened_document_shows_its_image_as_the_file_is_now_never_what_it_held() {
    let mut world = start();
    let file = std::sync::Arc::new(std::sync::Mutex::new(RED));
    let on_disk = file.clone();
    world
        .daemon
        .on_file_open(move |_| Ok(png(*on_disk.lock().unwrap())));
    let chart_shape = |world: &World| {
        let [_, _, w, h] = world
            .screen()
            .bounds(Target::role("image").name("chart"))
            .unwrap();
        w / h
    };
    world.daemon.emit(content("![chart](chart.png)"));
    world.settle();
    assert_eq!(chart_shape(&world), 4.0 / 3.0);

    *file.lock().unwrap() = GREEN;
    world.daemon.emit(content("# Chart\n\n![chart](chart.png)"));
    world.settle();
    assert_eq!(chart_shape(&world), 4.0);

    arrange(&mut world, row(vec![pane("a")]), 2);
    *file.lock().unwrap() = RED;
    arrange(
        &mut world,
        row(vec![pane("a"), document_tile("m", PLAN)]),
        3,
    );
    let returned = shown(&world);
    assert!(returned.iter().any(|t| t == "Loading…"), "{returned:?}");
    assert!(!returned.iter().any(|t| t == "Chart"), "{returned:?}");
    world.daemon.emit(content("# Chart\n\n![chart](chart.png)"));
    world.settle();

    assert_eq!(chart_shape(&world), 4.0 / 3.0);
    rest(&mut world);
}

#[test]
fn a_screen_reader_follows_the_keyboard_and_a_document_keeps_both_when_its_file_changes() {
    let mut world = start();
    world.daemon.emit(content("# Plan\n\nFirst step."));
    world.settle();
    let focused = |world: &World| {
        let node = world.screen().focused()?;
        Some((node.key?, node.name?))
    };
    let holder = |world: &mut World| {
        world.automate("state", json!({"of": "window"})).unwrap()["keyboard"]["pane"].clone()
    };

    world.gesture(|app| app.click(Target::key("terminal.r-a")));
    assert_eq!(
        focused(&world),
        Some(("terminal.r-a".to_owned(), "Agent a · unknown".to_owned()))
    );
    world.gesture(|app| app.click(Target::key("tile.m.document")));
    assert_eq!(
        focused(&world),
        Some(("tile.m.document".to_owned(), "Plan".to_owned()))
    );
    assert_eq!(holder(&mut world), "m");

    world.daemon.emit(content("# Plan\n\nSecond step."));
    world.settle();
    assert_eq!(holder(&mut world), "m");
    assert_eq!(
        focused(&world),
        Some(("tile.m.document".to_owned(), "Plan".to_owned()))
    );
}

#[test]
fn a_right_click_on_a_documents_link_offers_to_open_it_open_it_in_the_browser_or_copy_it() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    std::fs::write(root.join("setup.md"), "# Setup").unwrap();
    let readme = root.join("README.md").to_string_lossy().into_owned();
    let mut world = start();
    world.daemon.emit(DesktopTileContentMessage {
        path: readme,
        ..content("[site](https://example.test/docs) [guide](setup.md) [run](setup.command)")
    });
    world.settle();

    world.gesture(|app| app.right_click(Target::key("https://example.test/docs")));
    assert_eq!(
        link_menu(&world),
        [
            ("Open link".to_owned(), true),
            ("Open in default browser".to_owned(), true),
            ("Copy link".to_owned(), true),
        ]
    );
    assert!(
        world.opened_links().is_empty(),
        "a right-click opens nothing"
    );
    pick(&mut world, "copy");
    assert_eq!(
        copied(&mut world).as_deref(),
        Some("https://example.test/docs")
    );
    world.gesture(|app| app.right_click(Target::key("https://example.test/docs")));
    pick(&mut world, "open-default");
    assert_eq!(world.opened_links(), ["https://example.test/docs"]);

    world.gesture(|app| app.right_click(Target::key("setup.md")));
    assert_eq!(
        link_menu(&world),
        [
            ("Open link".to_owned(), true),
            ("Copy link".to_owned(), true)
        ]
    );
    pick(&mut world, "copy");
    let guide = root.join("setup.md").to_string_lossy().into_owned();
    assert_eq!(copied(&mut world), Some(guide.clone()));
    world.gesture(|app| app.right_click(Target::key("setup.md")));
    pick(&mut world, "open");
    let opened_md = world.daemon.sent_of("open_markdown");
    assert_eq!(opened_md.len(), 1, "{opened_md:?}");
    assert_eq!(opened_md[0]["path"].as_str(), Some(guide.as_str()));

    world.gesture(|app| app.right_click(Target::key("setup.command")));
    assert_eq!(
        link_menu(&world),
        [
            ("Open link".to_owned(), true),
            ("Copy link".to_owned(), true)
        ]
    );
    pick(&mut world, "copy");
    assert_eq!(
        copied(&mut world),
        Some(root.join("setup.command").to_string_lossy().into_owned())
    );
    rest(&mut world);
}

#[test]
fn an_image_that_failed_stays_missing_until_its_document_changes() {
    let mut world = start();
    world
        .daemon
        .on_file_open(|_| Err("no such file".to_owned()));
    world.daemon.emit(content("![gone](img/gone.png)\n"));
    world.settle();
    world.daemon.emit(content("![gone](img/gone.png)\n"));
    world.settle();
    assert_eq!(world.daemon.sent_of("file_open").len(), 1);
    assert!(shown(&world).iter().any(|t| t == "[missing image: gone]"));

    world
        .daemon
        .emit(content("![gone](img/gone.png)\n\nNow written.\n"));
    world.settle();
    assert_eq!(world.daemon.sent_of("file_open").len(), 2);
}

#[test]
fn a_diagram_that_cannot_be_drawn_says_so_above_its_source() {
    let mut world = start();
    world.daemon.emit(content(
        "```mermaid\nflowchart LR\n  A --> B\n```\n\n```mermaid\nnosuchdiagram\n  Todo\n```\n",
    ));
    world.settle();
    let figures = world
        .screen()
        .all(Target::role("figure").name("Flowchart"))
        .len();
    assert_eq!(figures, 1, "{}", world.screen());
    let shown = shown(&world);
    let says = |words: &str| shown.iter().filter(|text| text.contains(words)).count();
    assert_eq!(says("Diagram failed to render"), 1, "{shown:?}");
    assert_eq!(says("nosuchdiagram"), 1, "{shown:?}");
}

#[test]
fn a_diagram_node_wears_its_authors_colour_under_a_label_that_reads() {
    let mut world = start();
    world.daemon.emit(content(
        "```mermaid\nflowchart LR\n  M[You merge]:::human\n  \
         classDef human fill:#89b4fa,stroke:#89b4fa,color:#1e1e2e\n```",
    ));
    world.settle();

    let label = world.pixels_when("n:M.t0", |_| true);

    let shades: Vec<[u8; 3]> = (label.rgba().as_chunks::<4>().0.iter())
        .map(|&[r, g, b, _]| [r, g, b])
        .collect();
    let [r, _, b] = shades[0];
    assert!(
        b > r.saturating_add(30),
        "a blue node is drawn {:?}",
        shades[0]
    );
    let light = |shade: &[u8; 3]| shade.iter().map(|c| u32::from(*c)).sum::<u32>();
    let spread = shades.iter().map(light).max().unwrap() - shades.iter().map(light).min().unwrap();
    assert!(
        spread > 300,
        "the label stands {spread} of 765 from its node"
    );
}
