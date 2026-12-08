use super::*;

const INDEX: &str = "# Index\n";

/// The Notebook's markdown files, as the daemon indexes them.
fn serve_index(world: &World, disk: &Disk) {
    let disk = disk.clone();
    world.daemon.on("fs_index", move |r| {
        let files: Vec<String> = disk
            .0
            .lock()
            .unwrap()
            .keys()
            .filter(|p| p.ends_with(".md"))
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

fn run(world: &mut World, action: &str) {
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

fn markdown_edit_tile(id: &str, path: &str, session: &str) -> Value {
    json!({
        "type": "tile",
        "tile_id": id,
        "tile_kind": "markdown",
        "tile_params": json!({ "path": path, "mode": "edit" }).to_string(),
        "tile_session_id": session,
    })
}

/// The markdown tile in edit mode the app asked the daemon to open, placed on the desktop.
fn place_opened(world: &mut World, id: &str, revision: i64) -> (String, Value) {
    let opened = world
        .daemon
        .sent_of("open_markdown")
        .pop()
        .expect("a markdown tile is opened");
    let path = opened["path"].as_str().unwrap();
    let session = opened["session_id"].as_str().unwrap_or("s-a");
    arrange(
        world,
        row(vec![pane("a"), markdown_edit_tile(id, path, session)]),
        revision,
    );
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

    let (tile, opened) = place_opened(&mut world, "tile-md-note", 2);
    assert_eq!(
        opened["path"],
        json!(format!("{NOTEBOOK}/writing-inbox/launch-post.md"))
    );
    assert_eq!(opened["mode"], json!("edit"));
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
    let (_, opened) = place_opened(&mut world, "tile-md-index", 2);
    assert_eq!(
        opened["path"],
        json!(format!("{NOTEBOOK}/knowledge/index.md"))
    );
    assert_eq!(opened["mode"], json!("edit"));

    run(&mut world, "note.new");
    name_note(&mut world, "index");
    assert!(world.daemon.sent_of("fs_write").is_empty());
    assert_eq!(
        world.daemon.sent_of("open_markdown").len(),
        1,
        "the note already beside the session is shown, not reopened twice"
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
    assert_eq!(opened["mode"], json!("edit"));
}

#[test]
fn an_empty_desktops_launcher_writes_a_note_and_goes_back_to_places() {
    let disk = Disk::with(&[("knowledge/index.md", INDEX)]);
    let mut world = start_with(&disk, Some(row(vec![pane("a")])));
    serve_index(&world, &disk);
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "work".into(),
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
        d.press("alt+n");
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
    assert_eq!(opened[0]["mode"], json!("edit"));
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
fn picking_an_existing_read_mode_note_switches_it_to_edit_and_leaves_review_doc_in_read() {
    let plain_rel = "knowledge/index.md";
    let plain_full = format!("{NOTEBOOK}/{plain_rel}");
    let review_rel = "writing-inbox/pr-review.md";
    let review_full = format!("{NOTEBOOK}/{review_rel}");
    let disk = Disk::with(&[
        (plain_rel, INDEX),
        (review_rel, "---\nattn: review\n---\n# Review\n"),
    ]);
    let read_plain = json!({
        "type": "tile",
        "tile_id": "m-plain",
        "tile_kind": "markdown",
        "tile_params": plain_full,
        "tile_session_id": "s-a",
    });
    let read_review = json!({
        "type": "tile",
        "tile_id": "m-review",
        "tile_kind": "markdown",
        "tile_params": review_full,
        "tile_session_id": "s-a",
    });
    let mut world = start_with(&disk, Some(row(vec![pane("a"), read_plain, read_review])));
    serve_index(&world, &disk);
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m-plain".into(),
        tile_kind: "markdown".into(),
        path: plain_full.clone(),
        content: INDEX.into(),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m-review".into(),
        tile_kind: "markdown".into(),
        path: review_full.clone(),
        content: "---\nattn: review\n---\n# Review\n".into(),
        review: Some(attn_protocol::ReviewBundle::default()),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();

    run(&mut world, "note.new");
    name_note(&mut world, "Index");
    assert!(world.daemon.sent_of("open_markdown").is_empty());
    let shown = world.daemon.sent_of("desktop_show_leaf");
    assert!(
        shown.iter().any(|m| m["leaf_id"] == json!("m-plain")),
        "existing read-mode tile is shown: {shown:?}"
    );
    let updated = world.daemon.sent_of("desktop_update_tile");
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0]["tile_id"], json!("m-plain"));
    let parsed: Value = serde_json::from_str(updated[0]["tile_params"].as_str().unwrap()).unwrap();
    assert_eq!(parsed, json!({ "path": plain_full, "mode": "edit" }));

    run(&mut world, "note.new");
    name_note(&mut world, "Pr review");
    assert!(world.daemon.sent_of("open_markdown").is_empty());
    assert!(
        world
            .daemon
            .sent_of("desktop_show_leaf")
            .iter()
            .any(|m| m["leaf_id"] == json!("m-review")),
        "existing review tile is shown"
    );
    assert_eq!(
        world.daemon.sent_of("desktop_update_tile").len(),
        1,
        "review document must stay in Read mode when picked from Note launcher"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}
