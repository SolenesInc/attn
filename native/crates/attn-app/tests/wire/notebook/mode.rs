use super::*;

#[test]
fn mermaid_fence_draws_as_a_diagram_in_the_editor_and_expands_on_click() {
    let source = "# Architecture\n\n```mermaid\n%%{init: {\"theme\": \"neutral\"}}%%\nflowchart LR\n  A[Start] --> B[End]\n```\n\nClosing line.\n";
    let disk = Disk::with(&[("knowledge/arch.md", source)]);
    let mut world = start_with(
        &disk,
        Some(row(vec![pane("a"), editor_tile("n", "knowledge/arch.md")])),
    );

    assert!(
        world
            .screen()
            .find(Target::role("figure").name("Diagram"))
            .is_some(),
        "closed mermaid fence draws a diagram figure when caret is outside: {}",
        world.screen()
    );
    assert!(
        !shows_line(&world, "flowchart LR"),
        "raw mermaid source stays hidden while the caret is outside"
    );

    world.gesture(|d| d.click(Target::role("figure").name("Diagram")));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::role("figure").name("Diagram"))
            .is_none(),
        "clicking the drawn diagram moves the caret inside"
    );
    assert!(
        shows_line(&world, "flowchart LR"),
        "raw mermaid source is revealed when the caret moves inside"
    );

    world.gesture(|d| d.press("mod+down"));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::role("figure").name("Diagram"))
            .is_some(),
        "moving the caret back outside re-renders the diagram"
    );
    assert!(!shows_line(&world, "flowchart LR"));
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn markdown_tile_switches_between_read_and_edit_shares_batch_draft_and_keeps_links_pinned() {
    let rel = "writing-inbox/plan.md";
    let full = format!("{NOTEBOOK}/{rel}");
    let body = "# Plan\n\nShip the unified tile with [other](/knowledge/other.md).\n";
    let disk = Disk::with(&[(rel, body), ("knowledge/other.md", "# Other\n")]);
    let tile = json!({
        "type": "tile",
        "tile_id": "m",
        "tile_kind": "markdown",
        "tile_params": full,
        "tile_session_id": "s-a",
    });
    let mut world = start_with(&disk, Some(row(vec![pane("a"), tile])));
    let existing_read_mark = json!({
        "id": "m-read-1",
        "type": "comment",
        "text": "Earlier read-mode note.",
        "created_at": 1,
        "anchor": {
            "block_id": "b1-paragraph",
            "exact": "Ship the unified tile",
            "prefix": "",
            "suffix": " with",
            "start_line": 3,
            "end_line": 3,
            "start": 0,
            "end": 21,
            "content_hash": "hash-read-1"
        }
    });
    let _drafts = super::agent::serve_annotations_with(&world, vec![existing_read_mark]);
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: full.clone(),
        content: body.into(),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();

    assert!(
        world
            .screen()
            .find(Target::key("tile.m.document.mode.read"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("tile.m.document.mode.edit"))
            .is_some()
    );

    world.gesture(|d| d.click(Target::key("tile.m.document.mode.edit")));
    world.settle();
    let switched = world.daemon.sent_of("desktop_update_tile").pop().unwrap();
    assert_eq!(switched["tile_id"], json!("m"));
    let switched_params: Value =
        serde_json::from_str(switched["tile_params"].as_str().unwrap()).unwrap();
    assert_eq!(switched_params, json!({ "path": full, "mode": "edit" }));

    let edit_tree = row(vec![
        pane("a"),
        json!({
            "type": "tile",
            "tile_id": "m",
            "tile_kind": "markdown",
            "tile_params": json!({ "path": full, "mode": "edit" }).to_string(),
            "tile_session_id": "s-a",
        }),
    ]);
    let mut edit_desktop = desktop(edit_tree, 2);
    edit_desktop.active_pane_id = "m".into();
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        },
        desktops: vec![edit_desktop],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.editor"))
            .is_some()
    );
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.fold.tree"))
            .is_none(),
        "pinned markdown tile hides the duplicate folder breadcrumb bar"
    );
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.document.sheet.header"))
            .is_none(),
        "pinned markdown tile omits the redundant sheet header row"
    );

    world.gesture(|d| {
        d.click(Target::key("notebook.tile.m.editor"));
        d.press("mod+up");
        d.press("down");
        d.press("down");
        d.press("shift+end");
        d.press("mod+alt+/");
    });
    world.settle();
    world.gesture(|d| {
        d.type_text("Check this wording.");
        d.press("enter");
    });
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("tile.m.document.send"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("Send 2 to Agent a")
    );
    assert!(
        world
            .daemon
            .sent_of("markdown_annotations_submit")
            .is_empty()
    );

    let is_mac = rune::KeyPlatform::current() == rune::KeyPlatform::Mac;
    let toggle_chord = if is_mac {
        "mod+alt+e"
    } else {
        "mod+alt+shift+e"
    };
    world.gesture(|d| {
        d.press(toggle_chord);
    });
    world.settle();
    let toggled = world.daemon.sent_of("desktop_update_tile");
    assert!(
        toggled.iter().any(|m| m["tile_params"] == json!(full)),
        "toggleMode chord switches back to Read instead of inserting backticks"
    );

    world
        .automate("run", json!({ "name": "file.open" }))
        .unwrap();
    world.settle();
    assert!(
        world.screen().find(Target::key("opener.field")).is_some(),
        "file.open in an active pinned document tile opens the global recent-files opener"
    );
    assert!(
        world
            .screen()
            .find(Target::key("notebook.finder.field"))
            .is_none()
    );
    world.gesture(|d| d.press("escape"));
    world.settle();

    world.gesture(|d| d.click(Target::key("tile.m.document.mode.read")));
    world.settle();
    let back_to_read = world.daemon.sent_of("desktop_update_tile").pop().unwrap();
    assert_eq!(back_to_read["tile_params"], json!(full));

    arrange(
        &mut world,
        row(vec![
            pane("a"),
            json!({
                "type": "tile",
                "tile_id": "m",
                "tile_kind": "markdown",
                "tile_params": full,
                "tile_session_id": "s-a",
            }),
        ]),
        3,
    );
    assert_eq!(
        world
            .screen()
            .find(Target::key("tile.m.document.send"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("Send 2 to Agent a"),
        "both Read-mode and Edit-mode marks stay in the shared draft after returning to Read mode"
    );
    world.gesture(|d| d.click(Target::role("link").name("other")));
    world.settle();
    let opened = world.daemon.sent_of("open_markdown");
    assert!(
        opened
            .iter()
            .any(|m| m["path"] == json!(format!("{NOTEBOOK}/knowledge/other.md"))),
        "root-absolute Notebook link resolves against notebook.root in Read mode: {opened:?}"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn notebook_tracks_back_forward_history_and_ranks_recent_notes_first_in_finder() {
    let disk = Disk::with(&[
        ("aaa-first.md", "# First\n"),
        ("bbb-visited.md", "# Visited\n"),
        ("knowledge/agent-plan.md", "# Agent plan\n"),
        ("mmm-older.md", "# Older frequent\n"),
        ("zzz-other.md", "# Other\n"),
    ]);
    let tree = row(vec![pane("a"), editor_tile("n", "bbb-visited.md")]);
    let mut world = start_with(&disk, Some(tree.clone()));
    let mut active = desktop(tree, 2);
    active.active_pane_id = "n".into();
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        },
        desktops: vec![active],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    world.daemon.on("fs_index", |r| {
        json!({
            "event": "fs_index_result",
            "request_id": r["request_id"],
            "success": true,
            "root": NOTEBOOK,
            "files": [
                "aaa-first.md",
                "bbb-visited.md",
                "knowledge/agent-plan.md",
                "mmm-older.md",
                "zzz-other.md"
            ],
            "truncated": false
        })
    });
    world.daemon.on("recent_files", |r| {
        json!({
            "event": "recent_files_result",
            "request_id": r["request_id"],
            "success": true,
            "files": [
                {
                    "path": format!("{NOTEBOOK}/mmm-older.md"),
                    "source": "opened",
                    "count": 4,
                    "last_at": "2026-11-12T08:50:00Z"
                },
                {
                    "path": format!("{NOTEBOOK}/knowledge/agent-plan.md"),
                    "source": "edited",
                    "count": 1,
                    "last_at": "2026-11-12T08:58:00Z"
                }
            ]
        })
    });

    let back = world
        .screen()
        .get(Target::key("notebook.tile.n.history.back"));
    assert!(back.states.iter().any(|s| s == "disabled"));

    world.gesture(|d| d.click(Target::key("notebook.tile.n.surface")));
    world.settle();
    world
        .automate("run", json!({ "name": "file.open" }))
        .unwrap();
    world.settle();
    world.gesture(|d| {
        d.type_text("zzz");
        d.press("enter");
    });
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.document.title"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("zzz-other")
    );

    world
        .automate("run", json!({ "name": "file.open" }))
        .unwrap();
    world.settle();
    let finder_rows: Vec<String> = world
        .screen()
        .descendants(Target::key("notebook.finder.list"))
        .into_iter()
        .filter_map(|n| n.key)
        .filter(|k| k.starts_with("notebook.finder.row.") && k.ends_with(".md"))
        .collect();
    assert_eq!(
        finder_rows,
        vec![
            "notebook.finder.row.bbb-visited.md",
            "notebook.finder.row.knowledge/agent-plan.md",
            "notebook.finder.row.mmm-older.md",
            "notebook.finder.row.zzz-other.md",
            "notebook.finder.row.aaa-first.md",
        ],
        "empty query orders in-window visit, then daemon recents newest-first, then current note, then alphabetical files"
    );
    let edited_badge = world
        .screen()
        .find(Target::key(
            "notebook.finder.row.knowledge/agent-plan.md.touched",
        ))
        .and_then(|n| n.name);
    assert!(
        edited_badge
            .as_deref()
            .is_some_and(|s| s.starts_with("edited ")),
        "recent edited row shows its edited touch badge, got {edited_badge:?}"
    );
    let opened_badge = world
        .screen()
        .find(Target::key("notebook.finder.row.mmm-older.md.touched"))
        .and_then(|n| n.name);
    assert!(
        opened_badge
            .as_deref()
            .is_some_and(|s| s.starts_with("opened ")),
        "recent opened row shows its opened touch badge, got {opened_badge:?}"
    );
    world.gesture(|d| d.press("escape"));
    world.settle();

    world.gesture(|d| d.click(Target::key("notebook.tile.n.history.back")));
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.document.title"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("bbb-visited")
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.n.history.forward")));
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.document.title"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("zzz-other")
    );

    world
        .automate("run", json!({ "name": "session.historyBack" }))
        .unwrap();
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.document.title"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("bbb-visited")
    );
    world
        .automate("run", json!({ "name": "session.historyForward" }))
        .unwrap();
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.document.title"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("zzz-other")
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn fullscreen_notebook_handles_history_key_chords_through_layer_routing() {
    let disk = Disk::with(&[
        ("knowledge/index.md", "# Index\n"),
        ("knowledge/second.md", "# Second\n"),
    ]);
    let mut world = start_with(&disk, Some(row(vec![pane("a")])));
    world.daemon.on("fs_index", |r| {
        json!({
            "event": "fs_index_result",
            "request_id": r["request_id"],
            "success": true,
            "root": NOTEBOOK,
            "files": ["knowledge/index.md", "knowledge/second.md"],
            "truncated": false
        })
    });
    open_fullscreen(&mut world);
    assert_eq!(
        world
            .screen()
            .find(Target::key("notebook.document.title"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("index")
    );
    world
        .automate("run", json!({ "name": "file.open" }))
        .unwrap();
    world.settle();
    world.gesture(|d| {
        d.type_text("second");
        d.press("enter");
    });
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("notebook.document.title"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("second")
    );
    let (back_chord, fwd_chord) = if rune::KeyPlatform::current() == rune::KeyPlatform::Mac {
        ("mod+[", "mod+]")
    } else {
        ("mod+shift+[", "mod+shift+]")
    };
    world.gesture(|d| d.press(back_chord));
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("notebook.document.title"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("index")
    );
    world.gesture(|d| d.press(fwd_chord));
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("notebook.document.title"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("second")
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_edit_mode_markdown_tile_on_a_file_outside_the_notebook_follows_the_file_when_it_changes_on_disk()
 {
    let disk = Disk::with(&[("plan.md", PLAN)]);
    let tile = json!({
        "type": "tile",
        "tile_id": "m",
        "tile_kind": "markdown",
        "tile_params": json!({ "path": "/work/a/plan.md", "mode": "edit" }).to_string(),
        "tile_session_id": "s-a",
    });
    let mut world = start_with(&disk, Some(row(vec![pane("a"), tile])));
    assert!(shows_line(&world, "Ship it."));
    let watches = world.daemon.sent_of("fs_watch");
    assert_eq!(watches.len(), 1, "{watches:?}");
    assert_eq!(watches[0]["root"], "/work/a");
    assert_eq!(watches[0]["path"], "plan.md");

    disk.put("plan.md", "# Plan\n\nThe agent rewrote this.\n");
    world.daemon.emit(FsChangedMessage {
        paths: vec!["plan.md".into()],
        origin: "agent".into(),
        root: "/private/work/a".into(),
        ..FsChangedMessage::new()
    });
    world.settle();
    assert!(
        shows_line(&world, "The agent rewrote this."),
        "the editor shows what the agent wrote: {}",
        world.screen()
    );
    assert!(world.daemon.sent_of("fs_write").is_empty());
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn clicking_search_button_on_unfocused_editor_tile_focuses_finder() {
    let disk = Disk::with(&[
        ("knowledge/index.md", "# Index\n"),
        ("knowledge/second.md", "# Second\n"),
    ]);
    let mut world = start_with(
        &disk,
        Some(row(vec![pane("a"), editor_tile("n", "knowledge/index.md")])),
    );
    world.daemon.on("fs_index", |r| {
        json!({
            "event": "fs_index_result",
            "request_id": r["request_id"],
            "success": true,
            "root": NOTEBOOK,
            "files": ["knowledge/index.md", "knowledge/second.md"],
            "truncated": false
        })
    });

    world.gesture(|d| d.click(Target::key("notebook.tile.n.search")));
    world.settle();
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.finder.field"),
        "expected finder field to receive focus after clicking search on unfocused tile"
    );
    let mut active = desktop(
        row(vec![pane("a"), editor_tile("n", "knowledge/index.md")]),
        2,
    );
    active.active_pane_id = "n".into();
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        },
        desktops: vec![active],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.finder.field"),
        "finder field keeps focus when desktop_show_leaf lands"
    );
    world.gesture(|d| {
        d.type_text("second");
        d.press("enter");
    });
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("notebook.tile.n.document.title"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("second")
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn pinned_external_markdown_tile_watches_only_its_file_resolves_links_and_keeps_edit_on_conflict() {
    let external_root = "/outside/docs";
    let full = format!("{external_root}/spec.md");
    let body = Arc::new(Mutex::new(
        "# Spec\n\n[readme](../README.md)\n[script](./script.sh)\n".to_owned(),
    ));
    let conflict = Arc::new(Mutex::new(false));
    let disk = Disk::default();
    let edit_tile = json!({
        "type": "tile",
        "tile_id": "m",
        "tile_kind": "markdown",
        "tile_params": json!({ "path": full, "mode": "edit" }).to_string(),
        "tile_session_id": "s-a",
    });
    let mut world = start_with(&disk, Some(row(vec![pane("a")])));
    let read_body = body.clone();
    world.daemon.on("fs_read", move |r| {
        let root = r["root"].as_str().unwrap_or("");
        let path = r["path"].as_str().unwrap_or("");
        if root == external_root && path == "spec.md" {
            let content = read_body.lock().unwrap().clone();
            return json!({
                "event": "fs_read_result",
                "request_id": r["request_id"],
                "success": true,
                "result": {
                    "path": path,
                    "content": content,
                    "hash": hash(&content),
                },
            });
        }
        json!({
            "event": "fs_read_result",
            "request_id": r["request_id"],
            "success": false,
            "error": "not found",
        })
    });
    world.daemon.on("fs_watch", |r| {
        json!({
            "event": "fs_watch_result",
            "request_id": r["request_id"],
            "success": true,
            "root": r["root"],
        })
    });
    let conflict_flag = conflict.clone();
    let write_body = body.clone();
    world.daemon.on("fs_write", move |r| {
        if *conflict_flag.lock().unwrap() {
            return json!({
                "event": "fs_write_result",
                "request_id": r["request_id"],
                "success": true,
                "result": {
                    "path": r["path"],
                    "conflict": true,
                    "current_hash": "other-writer-hash",
                },
            });
        }
        let content = r["content"].as_str().unwrap_or("").to_owned();
        *write_body.lock().unwrap() = content.clone();
        json!({
            "event": "fs_write_result",
            "request_id": r["request_id"],
            "success": true,
            "result": {
                "path": r["path"],
                "conflict": false,
                "hash": hash(&content),
            },
        })
    });
    arrange(&mut world, row(vec![pane("a"), edit_tile]), 2);

    let watches = world.daemon.sent_of("fs_watch");
    assert!(
        watches
            .iter()
            .any(|m| m["root"] == json!(external_root) && m["path"] == json!("spec.md")),
        "expected non-recursive single-file fs_watch for spec.md, got {watches:?}"
    );
    let reads_before = world.daemon.sent_of("fs_read").len();
    world.daemon.emit(FsChangedMessage {
        root: external_root.into(),
        origin: "external".into(),
        paths: vec!["sibling.md".into()],
        ..FsChangedMessage::new()
    });
    world.settle();
    assert_eq!(
        world.daemon.sent_of("fs_read").len(),
        reads_before,
        "sibling change must not reload pinned external file"
    );

    *body.lock().unwrap() =
        "# Spec\n\nReloaded\n[readme](../README.md)\n[script](./script.sh)\n".to_owned();
    world.daemon.emit(FsChangedMessage {
        root: external_root.into(),
        origin: "external".into(),
        paths: vec!["spec.md".into()],
        ..FsChangedMessage::new()
    });
    world.settle();
    assert!(
        shows_line(&world, "Reloaded"),
        "target file change reloads pinned external file"
    );

    let cmd_mods = rune::Mods {
        cmd: true,
        logo: mac(),
        ctrl: !mac(),
        ..rune::Mods::default()
    };
    let click_label = |world: &mut World, label: &str| {
        let [x, y, _, height] = world
            .screen()
            .bounds(Target::role("label").name(label))
            .unwrap_or_else(|| panic!("link label {label:?} is on screen:\n{}", world.screen()));
        world.gesture(|d| d.hold(cmd_mods));
        world.gesture(|d| d.click_at((x + 2.0, y + height / 2.0)));
        world.gesture(|d| d.hold(rune::Mods::default()));
        world.settle();
    };
    click_label(&mut world, "readme");
    let opened = world.daemon.sent_of("open_markdown");
    assert_eq!(
        opened.len(),
        1,
        "parent-relative markdown link should call open_markdown once: {opened:?}"
    );
    assert_eq!(opened[0]["path"], json!("/outside/README.md"));

    click_label(&mut world, "script");
    assert_eq!(
        world.daemon.sent_of("open_markdown").len(),
        1,
        "non-markdown local script link must not call open_markdown"
    );

    *conflict.lock().unwrap() = true;
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.m.editor"));
        d.press("mod+down");
        d.type_text("\nDirty local edit.");
    });
    world.settle();
    let updates_before = world.daemon.sent_of("desktop_update_tile").len();
    world.gesture(|d| d.click(Target::key("tile.m.document.mode.read")));
    world.settle();
    assert_eq!(
        world.daemon.sent_of("desktop_update_tile").len(),
        updates_before,
        "save conflict on Edit to Read must stay in Edit mode"
    );
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.document.conflict"))
            .is_some(),
        "conflict notice stays visible when switching to Read fails"
    );
    world.advance(Duration::from_secs(10));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn callout_and_footnote_expand_raw_syntax_when_caret_enters_in_edit_mode() {
    let source = "# Spec\n\n> [!WARNING]\n> Check cache invalidation.\n\n```rust\nfn ready() -> bool { true }\n```\n\nBody text[^1] with named[^cache].\n\n[^1]: First note.\n[^cache]: Cache detail.\n";
    let disk = Disk::with(&[("knowledge/spec.md", source)]);
    let mut world = start_with(
        &disk,
        Some(row(vec![pane("a"), editor_tile("n", "knowledge/spec.md")])),
    );

    assert!(
        world
            .screen()
            .find(Target::role("label").name("Warning"))
            .is_some(),
        "callout header draws as its alert label while caret is outside:\n{}",
        world.screen()
    );
    assert!(
        !shows_line(&world, "[!WARNING]"),
        "raw [!WARNING] marker stays hidden while caret is outside"
    );
    assert!(shows_line(&world, "Check cache invalidation."));
    assert!(shows_line(&world, "Body text¹ with named[cache]."));
    assert!(shows_line(&world, "1: First note."));

    let [wx, wy, ww, wh] = world
        .screen()
        .bounds(Target::role("label").name("Warning"))
        .expect("callout header bounds");
    world.gesture(|d| d.click_at((wx + ww / 2.0, wy + wh / 2.0)));
    world.settle();
    assert!(
        shows_line(&world, "> [!WARNING]"),
        "clicking the callout header reveals raw [!WARNING] syntax:\n{}",
        world.screen()
    );
    assert!(
        world
            .screen()
            .find(Target::role("label").name("Warning"))
            .is_none(),
        "alert label hides while raw [!WARNING] line is active"
    );

    world.gesture(|d| {
        d.press("mod+down");
        d.press("up");
        d.press("up");
        d.press("up");
        d.press("up");
    });
    world.settle();
    assert!(
        shows_line(&world, "Body text[^1] with named[^cache]."),
        "moving caret onto footnote line reveals raw [^id] markers:\n{}",
        world.screen()
    );
    assert!(
        world
            .screen()
            .find(Target::role("label").name("Warning"))
            .is_some(),
        "callout collapses back to its rendered header once caret leaves"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn edit_mode_supports_quick_labels_picker_deletions_inspection_and_cross_mode_sync() {
    let rel = "writing-inbox/parity.md";
    let full = format!("{NOTEBOOK}/{rel}");
    let body = "# Parity\n\nAlpha sentence.\nBeta sentence.\nGamma sentence.\n";
    let disk = Disk::with(&[(rel, body)]);
    let edit_tile = |mode: &str| {
        json!({
            "type": "tile",
            "tile_id": "m",
            "tile_kind": "markdown",
            "tile_params": json!({ "path": full, "mode": mode }).to_string(),
            "tile_session_id": "s-a",
        })
    };
    let mut world = start_with(&disk, Some(row(vec![pane("a"), edit_tile("edit")])));
    let saved = super::agent::serve_annotations_with(&world, vec![]);
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: full.clone(),
        content: body.into(),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();

    let select_line = |world: &mut World, downs: usize| {
        world.gesture(|d| {
            d.click(Target::key("notebook.tile.m.editor"));
            d.press("mod+up");
            for _ in 0..downs {
                d.press("down");
            }
            d.press("shift+end");
        });
        world.settle();
    };

    select_line(&mut world, 2);
    for part in [
        "delete-chip",
        "comment-chip",
        "label-picker",
        "label.i-agree",
        "label.this-is-wrong",
        "label.clarify-this",
    ] {
        assert!(
            world
                .screen()
                .find(Target::key(format!("notebook.tile.m.editor.{part}")))
                .is_some(),
            "expected selection toolbar control {part}:\n{}",
            world.screen()
        );
    }

    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.label.i-agree")));
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("tile.m.document.send"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("Send 1 to Agent a")
    );

    select_line(&mut world, 3);
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.label-picker")));
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.label.pick.verify-this")));
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("tile.m.document.send"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("Send 2 to Agent a")
    );

    select_line(&mut world, 4);
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.delete-chip")));
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("tile.m.document.send"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("Send 3 to Agent a")
    );

    let persisted = saved.state.lock().unwrap().0.clone();
    assert_eq!(persisted.len(), 3, "{persisted:?}");
    assert!(
        persisted
            .iter()
            .any(|m| m["quick_label_id"] == "i-agree" && m["anchor"]["exact"] == "Alpha sentence."),
        "expected i-agree mark anchored to Alpha sentence.: {persisted:?}"
    );
    assert!(
        persisted.iter().any(|m| {
            m["quick_label_id"] == "verify-this" && m["anchor"]["exact"] == "Beta sentence."
        }),
        "expected verify-this mark anchored to Beta sentence.: {persisted:?}"
    );
    let del_id = persisted
        .iter()
        .find(|m| m["type"] == "deletion" && m["anchor"]["exact"] == "Gamma sentence.")
        .and_then(|m| m["id"].as_str())
        .expect("deletion mark anchored to Gamma sentence.")
        .to_owned();
    let agree_id = persisted
        .iter()
        .find(|m| m["quick_label_id"] == "i-agree")
        .and_then(|m| m["id"].as_str())
        .expect("i-agree mark id")
        .to_owned();

    arrange(&mut world, row(vec![pane("a"), edit_tile("read")]), 2);
    for sentence in ["Alpha sentence.", "Beta sentence.", "Gamma sentence."] {
        assert!(
            world
                .screen()
                .find(Target::role("button").name(sentence))
                .is_some(),
            "mark for {sentence:?} saved in Edit mode renders in Read mode:\n{}",
            world.screen()
        );
    }

    arrange(&mut world, row(vec![pane("a"), edit_tile("edit")]), 3);
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.m.editor"));
        d.press("mod+up");
        for _ in 0..4 {
            d.press("down");
        }
        d.press("end");
    });
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key(format!(
                "notebook.tile.m.editor.mark-card.{del_id}"
            )))
            .is_none(),
        "caret at exclusive end of a mark does not open its inspection card"
    );
    world.gesture(|d| {
        d.press("home");
        d.press("shift+end");
    });
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key(format!(
                "notebook.tile.m.editor.mark-card.{del_id}"
            )))
            .is_none(),
        "non-empty selection over a mark shows the toolbar, not the inspection card"
    );
    world.gesture(|d| {
        d.press("home");
        d.press("right");
    });
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key(format!(
                "notebook.tile.m.editor.mark-card.{del_id}"
            )))
            .is_some(),
        "caret inside an existing mark opens its inspection card:\n{}",
        world.screen()
    );
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.mark-card.remove")));
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("tile.m.document.send"))
            .and_then(|n| n.name)
            .as_deref(),
        Some("Send 2 to Agent a")
    );
    assert!(
        saved
            .state
            .lock()
            .unwrap()
            .0
            .iter()
            .all(|m| m["id"].as_str() != Some(del_id.as_str())),
        "removed mark is dropped from persisted draft"
    );

    world.gesture(|d| d.click(Target::key("tile.m.document.notes")));
    world.settle();
    world.gesture(|d| {
        d.click(Target::key(format!(
            "tile.m.document.notes.card.{agree_id}"
        )))
    });
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key(format!(
                "notebook.tile.m.editor.mark-card.{agree_id}"
            )))
            .is_some(),
        "clicking a mark in the Notes drawer reveals its inspection card in Edit mode:\n{}",
        world.screen()
    );

    arrange(&mut world, row(vec![pane("a"), editor_tile("n", rel)]), 4);
    world.gesture(|d| d.click(Target::key("notebook.tile.n.notes")));
    world.settle();
    let screen = world.screen().to_string();
    assert!(
        screen.contains("I agree"),
        "notes menu names quick label:\n{screen}"
    );
    world.gesture(|d| d.click(Target::key("notebook.tile.n.notes.clear")));
    world.settle();
    assert!(saved.state.lock().unwrap().0.is_empty());
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn edit_mode_renders_read_style_frontmatter_nested_lists_tables_code_and_h1_title() {
    let rel = "knowledge/rollout-plan-edit.md";
    let full = format!("{NOTEBOOK}/{rel}");
    let body = "\
---
type: plan
status: active
owner: sync-team
---

# Outpost Snapshot Sync Plan

Drops ~~legacy polling~~ completely.

- Top bullet
  - Second level
    - Deep (`host`, **epoch**)
1. First step

| Component | Notes |
| --- | --- |
| `SnapshotIndex` | Marks **dirty** rows |

```rust
fn sync_epoch() -> u64 { 42 }
```

    ```rust
    fn nested_epoch() -> u64 { 7 }
    ```
";
    let disk = Disk::with(&[(rel, body)]);
    let tile = json!({
        "type": "tile",
        "tile_id": "m",
        "tile_kind": "markdown",
        "tile_params": json!({ "path": full, "mode": "edit" }).to_string(),
        "tile_session_id": "s-a",
    });
    let mut world = start_with(&disk, Some(row(vec![pane("a"), tile])));
    world.settle();

    let screen = world.screen();
    assert_eq!(
        screen.get(Target::key("tile.m")).name.as_deref(),
        Some("Outpost Snapshot Sync Plan"),
        "tile opened directly in Edit mode keeps the document's H1 title without desktop_tile_content"
    );
    assert_eq!(
        screen
            .get(Target::key("notebook.tile.m.editor.line.0.fm.0"))
            .name
            .as_deref(),
        Some("type plan")
    );
    let tile_b = screen.bounds(Target::key("tile.m")).expect("tile.m bounds");
    let status_b = screen
        .bounds(Target::key("notebook.tile.m.status.line"))
        .expect("status.line bounds");
    assert!(
        status_b[1] >= tile_b[1] && status_b[1] + status_b[3] <= tile_b[1] + tile_b[3] + 0.5,
        "edit tile footer fits inside tile bounds: tile={tile_b:?} status={status_b:?}"
    );
    assert_eq!(
        screen
            .get(Target::key("notebook.tile.m.editor.line.0.fm.1"))
            .name
            .as_deref(),
        Some("status active")
    );
    assert_eq!(
        screen
            .get(Target::key("notebook.tile.m.editor.line.0.fm.2"))
            .name
            .as_deref(),
        Some("owner sync-team")
    );
    let struck: Vec<_> = world
        .runtime()
        .elements()
        .into_iter()
        .filter(|e| !e.strikes.is_empty())
        .map(|e| (e.text.unwrap_or_default(), e.strikes))
        .collect();
    assert_eq!(
        struck,
        [("Drops legacy polling completely.".to_owned(), vec![[6, 20]])],
        "inline strikethrough paints over the struck span"
    );
    assert!(shows_line(&world, "First step"));

    let top_x = screen
        .bounds(Target::role("label").name("Top bullet"))
        .expect("top bullet label")[0];
    let mid_x = screen
        .bounds(Target::role("label").name("Second level"))
        .expect("second level label")[0];
    let deep_x = screen
        .bounds(Target::role("label").name("Deep (host, epoch)"))
        .expect("deep level label")[0];
    assert!(
        mid_x > top_x && deep_x > mid_x,
        "nested list items step right cleanly: top={top_x} mid={mid_x} deep={deep_x}"
    );
    let nested_code: Vec<String> = screen
        .descendants(Target::key("notebook.tile.m.editor.line.23"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect();
    assert!(
        nested_code.iter().any(|s| s.contains("fn nested_epoch()"))
            && nested_code.iter().all(|s| !s.contains("```")),
        "4-space indented closed code fence renders without literal backticks: {nested_code:?}"
    );

    let table_labels: Vec<String> = screen
        .descendants(Target::key("notebook.tile.m.editor.line.15"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect();
    assert!(
        table_labels
            .iter()
            .all(|s| !s.contains("`SnapshotIndex`") && !s.contains("**dirty**")),
        "collapsed table renders inline markdown instead of raw syntax: {table_labels:?}"
    );
    assert!(
        table_labels.iter().any(|s| s.contains("SnapshotIndex"))
            && table_labels.iter().any(|s| s.contains("Marks dirty rows")),
        "collapsed table draws parsed cell text: {table_labels:?}"
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.line.15")));
    world.settle();
    assert!(
        shows_line(&world, "| Component | Notes |") && shows_line(&world, "| --- | --- |"),
        "clicking a collapsed table opens raw pipe markdown for editing:\n{}",
        world.screen()
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.line.19")));
    world.settle();
    assert!(
        shows_line(&world, "```rust"),
        "clicking a collapsed code block expands its fenced source:\n{}",
        world.screen()
    );

    world.gesture(|d| d.press("mod+up"));
    world.settle();
    assert!(
        !shows_line(&world, "```rust")
            && world
                .screen()
                .descendants(Target::key("notebook.tile.m.editor.line.20"))
                .is_empty(),
        "leaving a closed code block collapses it back into a rendered card:\n{}",
        world.screen()
    );

    world.gesture(|d| {
        d.press("mod+f");
        d.type_text("sync_epoch");
    });
    world.settle();
    let expanded_code: Vec<String> = world
        .screen()
        .descendants(Target::key("notebook.tile.m.editor.line.20"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect();
    assert!(
        expanded_code
            .iter()
            .any(|s| s == "fn sync_epoch() -> u64 { 42 }"),
        "active find match inside a closed code block expands its code row: {expanded_code:?}"
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("notebook.tile.m.editor.findcount"))
            .name
            .as_deref(),
        Some("1 match")
    );
    world.gesture(|d| {
        d.press("escape");
        d.press("mod+f");
        d.type_text("SnapshotIndex");
    });
    world.settle();
    assert!(
        shows_line(&world, "| Component | Notes |"),
        "active find match inside a collapsed table expands its raw pipe rows:\n{}",
        world.screen()
    );

    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn outpost_markdown_tile_edits_saves_handles_conflict_and_follows_remote_changes() {
    let host = "outpost-far";
    let path = "/srv/notes/plan.md";
    let read_params = json!({ "host": host, "path": path }).to_string();
    let edit_params = json!({ "host": host, "path": path, "mode": "edit" }).to_string();
    let disk = Disk::with(&[]);
    let tile = json!({
        "type": "tile",
        "tile_id": "m",
        "tile_kind": "markdown",
        "tile_params": read_params,
        "tile_session_id": "s-a",
    });
    let mut world = start_with(&disk, Some(row(vec![pane("a"), tile])));
    let _drafts = super::agent::serve_annotations_with(&world, Vec::new());

    let writes: std::sync::Arc<std::sync::Mutex<Vec<Value>>> = Default::default();
    let next_conflict: std::sync::Arc<std::sync::Mutex<Option<String>>> = Default::default();
    let fail_writes: std::sync::Arc<std::sync::Mutex<Option<String>>> = Default::default();
    let writes_seen = writes.clone();
    let conflict_flag = next_conflict.clone();
    let fail_flag = fail_writes.clone();
    world.daemon.on("tile_document_write", move |cmd| {
        writes_seen.lock().unwrap().push(cmd.clone());
        let id = cmd.get("request_id").cloned().unwrap_or(Value::Null);
        if let Some(err) = fail_flag.lock().unwrap().clone() {
            return Some(json!({
                "event": "tile_document_write_result",
                "request_id": id,
                "success": false,
                "error": err,
            }));
        }
        if let Some(cur) = conflict_flag.lock().unwrap().take() {
            return Some(json!({
                "event": "tile_document_write_result",
                "request_id": id,
                "success": true,
                "conflict": true,
                "current_hash": cur,
            }));
        }
        Some(json!({
            "event": "tile_document_write_result",
            "request_id": id,
            "success": true,
            "hash": "h-saved",
        }))
    });

    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        host: Some(host.into()),
        path: path.into(),
        content: "# Remote Plan\n\nAlpha line.\n".into(),
        hash: Some("h-1".into()),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();

    world.gesture(|d| d.click(Target::key("tile.m.document.mode.edit")));
    world.settle();
    let switched = world.daemon.sent_of("desktop_update_tile").pop().unwrap();
    let switched_params: Value =
        serde_json::from_str(switched["tile_params"].as_str().unwrap()).unwrap();
    assert_eq!(
        switched_params,
        json!({ "host": host, "path": path, "mode": "edit" })
    );

    let edit_tree = row(vec![
        pane("a"),
        json!({
            "type": "tile",
            "tile_id": "m",
            "tile_kind": "markdown",
            "tile_params": edit_params,
            "tile_session_id": "s-a",
        }),
    ]);
    let mut edit_desktop = desktop(edit_tree, 2);
    edit_desktop.active_pane_id = "m".into();
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        },
        desktops: vec![edit_desktop],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();

    assert!(
        world.daemon.sent_of("fs_watch").is_empty(),
        "remote outpost tile relies on tile_documents_watch instead of local fs_watch"
    );
    assert!(shows_line(&world, "Alpha line."));

    *next_conflict.lock().unwrap() = Some("h-remote-2".into());
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.m.editor.line.2"));
        d.type_text("!");
    });
    world.advance(Duration::from_secs(2));
    world.settle();
    assert_eq!(writes.lock().unwrap().len(), 1);
    assert_eq!(writes.lock().unwrap()[0]["host"], json!(host));
    assert_eq!(writes.lock().unwrap()[0]["path"], json!(path));
    assert_eq!(writes.lock().unwrap()[0]["base_hash"], json!("h-1"));
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.document.overwrite"))
            .is_some(),
        "stale base_hash shows conflict banner:\n{}",
        world.screen()
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.document.overwrite")));
    world.settle();
    assert_eq!(writes.lock().unwrap().len(), 2);
    assert_eq!(writes.lock().unwrap()[1]["base_hash"], json!("h-remote-2"));
    assert_eq!(
        writes.lock().unwrap()[1]["content"],
        json!("# Remote Plan\n\nAlpha line.!\n")
    );

    world.gesture(|d| {
        d.click(Target::key("notebook.tile.m.editor.line.2"));
        d.type_text("!");
    });
    world.advance(Duration::from_secs(1));
    world.settle();
    assert_eq!(writes.lock().unwrap().len(), 3);
    assert_eq!(writes.lock().unwrap()[2]["base_hash"], json!("h-saved"));
    assert_eq!(
        writes.lock().unwrap()[2]["content"],
        json!("# Remote Plan\n\nAlpha line.!!\n")
    );

    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        host: Some(host.into()),
        path: path.into(),
        content: "# Remote Plan\n\nUpdated on outpost.\n".into(),
        hash: Some("h-remote-3".into()),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();
    assert!(
        shows_line(&world, "Updated on outpost."),
        "clean remote edit tile reloads from desktop_tile_content push:\n{}",
        world.screen()
    );

    world.gesture(|d| {
        d.click(Target::key("notebook.tile.m.editor.line.2"));
        d.press("home");
        d.press("shift+right");
        d.press("shift+right");
        d.press("shift+right");
    });
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.delete-chip")));
    world.settle();
    let saved = world
        .daemon
        .sent_of("markdown_annotations_save")
        .pop()
        .expect("annotation save sent");
    let doc_uri = saved["document_uri"].as_str().unwrap_or_default();
    assert_eq!(
        doc_uri, "attn://file/%2Fsrv%2Fnotes%2Fplan.md?host=outpost-far",
        "remote editor annotations keep outpost host in draft URI"
    );

    *fail_writes.lock().unwrap() = Some("far is unreachable".into());
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.m.editor.line.2"));
        d.type_text(" draft");
    });
    world.settle();
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        host: Some(host.into()),
        path: path.into(),
        content: String::new(),
        error: Some("far is unreachable".into()),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();
    assert!(
        world.screen().to_string().contains("draft")
            && world.screen().to_string().contains("far is unreachable"),
        "outpost disconnect preserves unsaved remote edits and surfaces the error:\n{}",
        world.screen()
    );

    world.advance(Duration::from_secs(5));
    world.settle();
    assert_eq!(
        writes.lock().unwrap().len(),
        3,
        "offline remote tile must not retry-storm tile_document_write"
    );
    assert!(
        world.runtime_is_at_rest(),
        "offline remote tile stays at rest with no repeating autosave timer"
    );

    *fail_writes.lock().unwrap() = None;
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        host: Some(host.into()),
        path: path.into(),
        content: "# Remote Plan\n\nUpdated on outpost.\n".into(),
        hash: Some("h-remote-3".into()),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();
    assert!(
        !world.screen().to_string().contains("far is unreachable"),
        "reconnect clears stale disconnect error:\n{}",
        world.screen()
    );
    world.advance(Duration::from_secs(1));
    world.settle();
    assert_eq!(writes.lock().unwrap().len(), 4);
    assert_eq!(writes.lock().unwrap()[3]["base_hash"], json!("h-remote-3"));
    assert_eq!(
        writes.lock().unwrap()[3]["content"],
        json!("# Remote Plan\n\nUpdated on outpost. draft\n")
    );
    world.advance(Duration::from_secs(3));
    world.settle();
    assert!(world.runtime_is_at_rest());
}
