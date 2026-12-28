use super::*;
use rune::Mods;

fn command() -> Mods {
    Mods {
        cmd: true,
        logo: mac(),
        ctrl: !mac(),
        ..Mods::default()
    }
}

fn title(world: &World) -> Option<String> {
    world
        .screen()
        .get(Target::key("notebook.tile.n.document.title"))
        .name
}

/// Presses at the start of line `line` in `editor`, where a link alone on its line begins.
fn press_editor_line(world: &mut World, editor: &str, line: usize, mods: Mods) {
    let [x, y, _, height] = world
        .screen()
        .bounds(Target::key(format!("{editor}.line.{line}")))
        .expect("the line is on screen");
    world.gesture(|d| d.hold(mods));
    world.gesture(|d| d.click_at((x + 2.0, y + height / 2.0)));
    world.gesture(|d| d.hold(Mods::default()));
    world.settle();
}

/// Presses at the start of editor line `line`, where a link alone on its line begins.
fn press_line(world: &mut World, line: usize, mods: Mods) {
    press_editor_line(world, "notebook.tile.n.editor", line, mods);
}

/// `# Anchor`, a link to its own heading on line 2, then sixty lines, `## Down below` on line 64 and sixty more.
fn anchor_note() -> String {
    let filler: String = (0..60).map(|i| format!("Detail {i}.\n")).collect();
    format!("# Anchor\n\n[down](#down-below)\n\n{filler}## Down below\n\n{filler}")
}

#[test]
fn a_command_press_on_a_link_in_an_editor_tile_opens_the_note_it_names_or_scrolls_to_its_heading_and_a_plain_press_follows_nothing()
 {
    let disk = Disk::with(&[
        ("knowledge/start.md", "# Start\n\n[sibling](sibling.md)\n"),
        (
            "knowledge/sibling.md",
            "# Sibling\n\n[deep](deep/anchor.md)\n",
        ),
        ("knowledge/deep/anchor.md", &anchor_note()),
    ]);
    let params = r#"{"path":"knowledge/start.md"}"#;
    let mut world = start_with(&disk, Some(row(vec![pane("a"), editor_tile("n", params)])));
    assert_eq!(title(&world).as_deref(), Some("start"));

    press_line(&mut world, 2, Mods::default());
    assert_eq!(
        title(&world).as_deref(),
        Some("start"),
        "a plain press puts the caret in the link and follows nothing"
    );
    press_line(&mut world, 0, Mods::default());

    press_line(&mut world, 2, command());
    assert_eq!(
        title(&world).as_deref(),
        Some("sibling"),
        "a link to a note beside this one opens it in the tile"
    );

    press_line(&mut world, 2, command());
    assert_eq!(
        title(&world).as_deref(),
        Some("anchor"),
        "a link into a folder opens that note in the tile"
    );

    let viewport = top_of(&world, "notebook.tile.n.scroll");
    press_line(&mut world, 2, command());
    assert_eq!(
        title(&world).as_deref(),
        Some("anchor"),
        "a link to a heading of this note stays in it"
    );
    assert_eq!(
        top_of(&world, "notebook.tile.n.editor.line.64"),
        viewport,
        "the heading is scrolled to the top of the tile"
    );
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.tile.n.editor"),
        "the editor takes the keyboard"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_command_press_on_a_file_url_of_a_markdown_file_opens_it_in_the_reader_and_closes_fullscreen_notebook()
 {
    let disk = Disk::with(&[(
        "knowledge/index.md",
        "# Index\n\n[plan](file:///repo/plan.md)\n",
    )]);
    let params = r#"{"path":"knowledge/index.md"}"#;
    let mut world = start_with(&disk, Some(row(vec![pane("a"), editor_tile("n", params)])));
    world.daemon.on("open_markdown", |r| {
        json!({
            "event": "open_markdown_result",
            "request_id": r["request_id"],
            "path": r["path"],
            "success": true,
            "desktop_id": DESKTOP,
            "tile_id": "tile-plan",
        })
    });

    press_line(&mut world, 2, command());
    let opened = world.daemon.sent_of("open_markdown");
    assert_eq!(opened.len(), 1, "{opened:?}");
    assert_eq!(opened[0]["path"], json!("/repo/plan.md"));
    assert!(world.opened_links().is_empty());

    open_fullscreen(&mut world);
    assert!(
        world.screen().find(Target::key("notebook.title")).is_some(),
        "fullscreen Notebook covers the desktop"
    );
    press_editor_line(&mut world, "notebook.editor", 2, command());
    let opened = world.daemon.sent_of("open_markdown");
    assert_eq!(opened.len(), 2, "{opened:?}");
    assert_eq!(opened[1]["path"], json!("/repo/plan.md"));
    assert!(
        world.screen().find(Target::key("notebook.title")).is_none(),
        "opening the markdown tile closes the fullscreen Notebook"
    );
    assert!(world.opened_links().is_empty());
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_picture_linked_from_the_fullscreen_notebook_opens_over_it_and_closing_it_returns_to_the_note()
{
    let disk = Disk::with(&[("knowledge/index.md", "# Index\n\n[shot](shot.png)\n")]);
    let mut world = start(&disk);
    world
        .daemon
        .on_file_open(|_| Ok(include_bytes!("../../fixtures/square.png").to_vec()));
    open_fullscreen(&mut world);
    let keyboard = |world: &World| world.screen().focused().and_then(|n| n.key);
    let before = keyboard(&world);
    press_editor_line(&mut world, "notebook.editor", 2, command());
    world.settle_until("the picture draws", |world| {
        world
            .screen()
            .find(Target::role("image").name("shot.png"))
            .is_some()
    });

    world.gesture(|d| d.press("escape"));
    assert!(world.screen().find(Target::key("gallery")).is_none());
    assert!(
        world.screen().find(Target::key("notebook.title")).is_some(),
        "Escape closes the picture alone"
    );
    assert_eq!(
        keyboard(&world),
        before,
        "the Notebook has the keyboard back"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_command_press_on_a_link_to_a_line_of_code_in_the_notebook_puts_the_caret_on_that_line() {
    let code: String = (1..=60).map(|i| format!("// line {i}\n")).collect();
    let disk = Disk::with(&[("knowledge/start.md", "# Start\n\n[code](main.go#L42)\n")]);
    for params in [
        r#"{"path":"knowledge/start.md"}"#,
        r#"{"root":"/work/a","path":"knowledge/start.md"}"#,
    ] {
        disk.put("knowledge/main.go", &code);
        let mut world = start_with(&disk, Some(row(vec![pane("a"), editor_tile("n", params)])));

        press_line(&mut world, 2, command());
        assert_eq!(title(&world).as_deref(), Some("main.go"), "{params}");
        world.gesture(|app| app.type_text("here "));
        world.advance(Duration::from_secs(2));
        let saved = disk.get("knowledge/main.go").expect("the file is there");
        assert_eq!(
            saved.lines().position(|line| line.starts_with("here ")),
            Some(41),
            "{params}: what is typed lands at the start of line 42:\n{saved}"
        );
        world.advance(Duration::from_secs(3));
        assert!(world.runtime_is_at_rest(), "{params}");
    }
}

#[test]
fn a_link_to_a_line_wins_over_the_place_kept_for_the_tile_it_goes_to() {
    let code: String = (1..=200).map(|i| format!("Line {i}.\n\n")).collect();
    let disk = Disk::with(&[
        (
            "knowledge/index.md",
            "# Index\n\n[code](file:///work/a/long.go#L42)\n",
        ),
        ("long.go", &code),
    ]);
    let params = r#"{"root":"/work/a","path":"long.go"}"#;
    let mut world = start_with(&disk, Some(row(vec![pane("a"), editor_tile("n", params)])));
    world.gesture(|d| {
        d.update(|_, tx| {
            tx.instant();
            tx.scroll_to_y("notebook.tile.n.scroll", 3000.0);
        })
    });
    world.settle();
    let at = |world: &World| {
        let view = Target::key("notebook.tile.n.scroll");
        world.screen().scrolled(view)
    };
    assert_eq!(at(&world), Some(3000.0));
    open_fullscreen(&mut world);
    press_editor_line(&mut world, "notebook.editor", 2, command());
    let there = at(&world).expect("the tile shows again");
    assert!(there < 1500.0, "the tile went to line 42: {there}");
}
