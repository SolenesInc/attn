use super::*;
use attn_protocol::ProfileID;

const INDEX: &str = "# Index\n";

/// The Notebook's markdown files, as the daemon indexes them.
pub(super) fn serve_index(world: &World, disk: &Disk) {
    let disk = disk.clone();
    world.daemon.on("fs_index", move |r| {
        let files: Vec<String> = disk
            .0
            .lock()
            .unwrap()
            .keys()
            .filter(|p| p.ends_with(".md") || p.ends_with(".attndoc"))
            .cloned()
            .collect();
        json!({ "event": "fs_index_result", "request_id": r["request_id"], "success": true,
            "root": NOTEBOOK, "files": files, "truncated": false })
    });
    world.daemon.on("open_markdown", |r| {
        let path = r["path"].as_str().unwrap_or_default();
        json!({
            "event": "open_markdown_result",
            "request_id": r["request_id"],
            "success": true,
            "path": path,
            "desktop_id": DESKTOP,
            "tile_id": "tile-md-note"
        })
    });
}

pub(super) fn run(world: &mut World, action: &str) {
    world.automate("run", json!({ "name": action })).unwrap();
    world.settle();
}

fn folder_chip(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("new-session.note-folder"))
        .and_then(|n| n.name)
}

/// Types `title` in the launcher's Note kind and presses Enter.
fn name_note(world: &mut World, title: &str) {
    world.gesture(|d| {
        d.type_text(title);
        d.press("enter");
    });
    world.settle();
}

fn markdown_tile(id: &str, path: &str, session: &str) -> Value {
    json!({
        "type": "tile",
        "tile_id": id,
        "tile_kind": "markdown",
        "tile_params": json!({ "path": path }).to_string(),
        "tile_session_id": session,
    })
}

/// The unified markdown tile the app asked the daemon to open, placed on the desktop with its
/// initial content emitted.
fn place_opened(world: &mut World, disk: &Disk, id: &str, revision: i64) -> (String, Value) {
    let opened = world
        .daemon
        .sent_of("open_markdown")
        .pop()
        .expect("a markdown tile is opened");
    let path = opened["path"].as_str().unwrap().to_owned();
    let session = opened["session_id"].as_str().unwrap_or("s-a");
    let rel = path
        .strip_prefix(&format!("{NOTEBOOK}/"))
        .unwrap_or(path.as_str());
    let body = disk.get(rel).unwrap_or_default();
    arrange(
        world,
        row(vec![pane("a"), markdown_tile(id, &path, session)]),
        revision,
    );
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: id.into(),
        tile_kind: "markdown".into(),
        path,
        content: body,
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();
    (id.to_owned(), opened)
}

#[test]
fn a_note_named_in_the_launcher_is_written_to_the_inbox_and_opens_in_edit_mode_with_the_caret_under_its_title()
 {
    let disk = Disk::with(&[
        ("knowledge/index.md", INDEX),
        ("journal/2026-12-05.md", "# Friday\n"),
    ]);
    let mut world = start_with(&disk, Some(row(vec![pane("a")])));
    serve_index(&world, &disk);

    run(&mut world, "session.new");
    world.gesture(|d| d.press("alt+n"));
    world.settle();
    assert_eq!(folder_chip(&world).as_deref(), Some("writing-inbox/"));
    name_note(&mut world, "Launch post");

    let written = world.daemon.sent_of("fs_write");
    assert_eq!(written.len(), 1);
    assert_eq!(written[0]["path"], json!("writing-inbox/launch-post.md"));
    assert!(
        written[0].get("base_hash").is_none(),
        "a new note never overwrites"
    );
    assert_eq!(
        disk.get("writing-inbox/launch-post.md").as_deref(),
        Some("# Launch post\n\n")
    );
    assert!(world.screen().find(Target::key("new-session")).is_none());

    let (tile, opened) = place_opened(&mut world, &disk, "tile-md-note", 2);
    assert_eq!(
        opened["path"],
        json!(format!("{NOTEBOOK}/writing-inbox/launch-post.md"))
    );
    assert!(opened.get("mode").is_none(), "no mode field: {opened:?}");
    assert_eq!(opened["session_id"], json!("s-a"));
    assert_eq!(
        world
            .screen()
            .find(Target::key(format!("tile.{tile}.document.send.to")))
            .and_then(|n| n.name)
            .as_deref(),
        Some("Annotation destination: Agent a")
    );
    assert!(
        world
            .screen()
            .find(Target::key(format!("notebook.tile.{tile}.agent")))
            .is_none(),
        "pinned document tile uses the header destination picker, not a duplicate footer chip"
    );
    world.gesture(|d| d.type_text("We ship next week."));
    world.advance(Duration::from_secs(1));
    world.settle();
    assert_eq!(
        disk.get("writing-inbox/launch-post.md").as_deref(),
        Some("# Launch post\nWe ship next week.\n")
    );
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_title_that_names_an_existing_note_opens_it_without_writing_a_file() {
    let disk = Disk::with(&[("knowledge/index.md", INDEX)]);
    let mut world = start_with(&disk, Some(row(vec![pane("a")])));
    serve_index(&world, &disk);

    run(&mut world, "note.new");
    name_note(&mut world, "Index");
    assert!(world.daemon.sent_of("fs_write").is_empty());
    let (_, opened) = place_opened(&mut world, &disk, "tile-md-index", 2);
    assert_eq!(
        opened["path"],
        json!(format!("{NOTEBOOK}/knowledge/index.md"))
    );
    assert!(opened.get("mode").is_none(), "no mode field: {opened:?}");

    run(&mut world, "note.new");
    name_note(&mut world, "index");
    assert!(world.daemon.sent_of("fs_write").is_empty());
    assert_eq!(
        world.daemon.sent_of("open_markdown").len(),
        1,
        "the note already beside the session is shown, not reopened twice"
    );
    assert!(
        world
            .daemon
            .sent_of("desktop_show_leaf")
            .iter()
            .any(|m| m["leaf_id"] == json!("tile-md-index")),
        "existing unified markdown tile is focused"
    );
    assert!(
        world.daemon.sent_of("desktop_update_tile").is_empty(),
        "showing an existing note needs no tile update"
    );
}

#[test]
fn tab_picks_another_folder_and_the_next_note_starts_there() {
    let disk = Disk::with(&[
        ("knowledge/index.md", INDEX),
        ("journal/2026-12-05.md", "# Friday\n"),
    ]);
    let mut world = start_with(&disk, Some(row(vec![pane("a")])));
    serve_index(&world, &disk);

    run(&mut world, "note.new");
    world.gesture(|d| d.press("tab"));
    world.settle();
    assert_eq!(folder_chip(&world).as_deref(), Some("journal/"));
    world.gesture(|d| d.press("escape"));
    world.settle();
    assert!(world.screen().find(Target::key("new-session")).is_none());

    run(&mut world, "note.new");
    assert_eq!(folder_chip(&world).as_deref(), Some("journal/"));
    name_note(&mut world, "Ideas");
    assert_eq!(
        world.daemon.sent_of("fs_write")[0]["path"],
        json!("journal/ideas.md")
    );
}

#[test]
fn a_note_written_meanwhile_under_the_same_name_opens_and_stays_as_it_was() {
    let disk = Disk::with(&[("knowledge/index.md", INDEX)]);
    let mut world = start_with(&disk, Some(row(vec![pane("a")])));
    serve_index(&world, &Disk::with(&[("knowledge/index.md", INDEX)]));
    run(&mut world, "note.new");
    disk.put(
        "writing-inbox/launch-post.md",
        "# Launch post\n\nAlready here.\n",
    );
    name_note(&mut world, "Launch post");

    assert_eq!(world.daemon.sent_of("fs_write").len(), 1);
    assert_eq!(
        disk.get("writing-inbox/launch-post.md").as_deref(),
        Some("# Launch post\n\nAlready here.\n")
    );
    let opened = world
        .daemon
        .sent_of("open_markdown")
        .pop()
        .expect("the note opens");
    assert_eq!(
        opened["path"],
        json!(format!("{NOTEBOOK}/writing-inbox/launch-post.md"))
    );
    assert!(opened.get("mode").is_none(), "no mode field: {opened:?}");
}

#[test]
fn an_empty_desktops_launcher_writes_a_note_and_goes_back_to_places() {
    let disk = Disk::with(&[("knowledge/index.md", INDEX)]);
    let mut world = start_with(&disk, Some(row(vec![pane("a")])));
    serve_index(&world, &disk);
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        },
        desktops: vec![Desktop {
            tree_json: String::new(),
            panes: vec![],
            active_pane_id: String::new(),
            ..desktop(row(vec![pane("a")]), 2)
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("launcher.path.field"))
            .is_some(),
        "{}",
        world.screen()
    );

    world.gesture(|d| {
        d.click(Target::key("launcher.path.field"));
        d.click(Target::key("launcher.kind.note"));
    });
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("launcher.note-folder"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("writing-inbox/")
    );
    name_note(&mut world, "Launch post");
    assert_eq!(
        world.daemon.sent_of("fs_write")[0]["path"],
        json!("writing-inbox/launch-post.md")
    );
    let opened = world.daemon.sent_of("open_markdown");
    assert_eq!(opened.len(), 1);
    assert_eq!(
        opened[0]["path"],
        json!(format!("{NOTEBOOK}/writing-inbox/launch-post.md"))
    );
    assert!(
        opened[0].get("mode").is_none(),
        "no mode field: {:?}",
        opened[0]
    );
    assert!(
        opened[0].get("session_id").is_none(),
        "empty desktop launcher omits session_id: {:?}",
        opened[0]
    );
    assert!(
        world
            .screen()
            .find(Target::key("launcher.note-folder"))
            .is_none(),
        "the launcher leaves the Note kind"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn launcher_creates_attndoc_natively_when_enabled_and_keeps_existing_md_untouched() {
    let disk = Disk::with(&[
        ("knowledge/index.md", INDEX),
        ("writing-inbox/legacy-note.md", "# Legacy Note\nKeep me.\n"),
    ]);
    let mut world = start_with(&disk, Some(row(vec![pane("a")])));
    serve_index(&world, &disk);
    world.daemon.emit(attn_protocol::SettingsUpdatedMessage {
        settings: Some(std::collections::BTreeMap::from([
            ("notebook.root.effective".into(), NOTEBOOK.into()),
            ("attn_docs_enabled".into(), "true".into()),
        ])),
        ..attn_protocol::SettingsUpdatedMessage::new()
    });
    world.settle();

    run(&mut world, "note.new");
    name_note(&mut world, "Legacy Note");
    assert!(
        world.daemon.sent_of("fs_write").is_empty(),
        "existing .md note must open untouched without creating an .attndoc duplicate"
    );
    assert_eq!(
        disk.get("writing-inbox/legacy-note.md").as_deref(),
        Some("# Legacy Note\nKeep me.\n")
    );
    assert_eq!(
        world.daemon.sent_of("open_markdown").last().unwrap()["path"],
        json!(format!("{NOTEBOOK}/writing-inbox/legacy-note.md"))
    );

    run(&mut world, "note.new");
    name_note(&mut world, "Fresh Plan");
    let writes = world.daemon.sent_of("fs_write");
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0]["path"], json!("writing-inbox/fresh-plan.attndoc"));
    let written = disk
        .get("writing-inbox/fresh-plan.attndoc")
        .expect("new .attndoc written");
    let parsed: Value = serde_json::from_str(&written).expect("valid canonical attn doc JSON");
    assert_eq!(parsed["v"], json!(1));
    assert_eq!(parsed["blocks"][0]["t"], json!("h1"));
    assert_eq!(parsed["blocks"][0]["c"][0], json!("Fresh Plan"));
    assert_eq!(parsed["blocks"][1]["t"], json!("p"));
    assert_eq!(
        world.daemon.sent_of("open_markdown").last().unwrap()["path"],
        json!(format!("{NOTEBOOK}/writing-inbox/fresh-plan.attndoc"))
    );
    assert!(world.runtime_is_at_rest());
}
