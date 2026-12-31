use super::*;
use attn_protocol::ProfileID;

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
fn a_mermaid_fence_that_cannot_be_drawn_says_so_in_the_editor() {
    let source = "# Architecture\n\n```mermaid\nnosuchdiagram\n  Todo\n```\n\nClosing line.\n";
    let disk = Disk::with(&[("knowledge/arch.md", source)]);
    let world = start_with(
        &disk,
        Some(row(vec![pane("a"), editor_tile("n", "knowledge/arch.md")])),
    );
    assert!(
        shows_line(&world, "Diagram failed to render"),
        "{}",
        world.screen()
    );
}

#[test]
fn a_hyphenated_name_in_inline_code_stays_on_one_line_of_the_editor() {
    let leads: Vec<String> = (8..=14).map(|n| "word ".repeat(n)).collect();
    let body: String = leads
        .iter()
        .flat_map(|lead| {
            ["cargo-mutants", "cargo_mutants"].map(|name| format!("{lead}`{name}`\n\n"))
        })
        .collect();
    let disk = Disk::with(&[("knowledge/names.md", &body)]);
    let world = start_with(
        &disk,
        Some(row(vec![pane("a"), editor_tile("n", "knowledge/names.md")])),
    );
    let widths = |name: &str| -> Vec<f32> {
        world
            .runtime()
            .elements()
            .iter()
            .filter(|e| e.text.as_deref().is_some_and(|said| said.ends_with(name)))
            .map(|e| e.text_size.expect("a drawn line")[0])
            .collect()
    };
    let hyphenated = widths("cargo-mutants");
    assert_eq!(hyphenated.len(), leads.len(), "every line is on screen");
    assert_eq!(
        hyphenated,
        widths("cargo_mutants"),
        "a line of the editor ends before the name, as the reader's does, not at its hyphen"
    );
}

#[test]
fn a_press_and_the_caret_follow_the_drawn_lines_beside_a_hyphenated_name_in_inline_code() {
    let leads: Vec<String> = (0..8)
        .map(|n| format!("{}{} ", "word ".repeat(11), "w".repeat(n)))
        .collect();
    let body: String = leads
        .iter()
        .map(|lead| format!("{lead}`cargo-mutants`\n\n"))
        .collect();
    let disk = Disk::with(&[("knowledge/names.md", &body)]);
    let mut world = start_with(
        &disk,
        Some(row(vec![pane("a"), editor_tile("n", "knowledge/names.md")])),
    );
    let line_px = attn_ui::system::Reading::Text.written().line_px();
    let caret = |world: &World| {
        let [_, y, _, height] = world
            .screen()
            .bounds(Target::key("notebook.tile.n.editor.caret"))
            .expect("a caret");
        y + height / 2.0
    };
    world.gesture(|d| d.click(Target::key("notebook.tile.n.editor.line.1")));
    world.settle();
    let mut wrapped = 0;
    for lead in &leads {
        let drawn = world
            .runtime()
            .elements()
            .iter()
            .find(|e| {
                e.text
                    .as_deref()
                    .is_some_and(|said| said.starts_with(lead.as_str()))
            })
            .map(|e| (e.rect, e.text_size.expect("a drawn line")))
            .expect("the line is on screen");
        let ([x, y, ..], [_, height]) = drawn;
        if height < 1.5 * line_px {
            continue;
        }
        wrapped += 1;
        world.gesture(|d| d.click_at((x + 1.0, y + 1.5 * line_px)));
        let second = caret(&world);
        assert!(
            second > y + line_px && second < y + 2.0 * line_px,
            "the caret stands on the line that was pressed"
        );
        world.gesture(|d| d.press("up"));
        assert!(caret(&world) < y + line_px, "Up reaches the first line");
        world.gesture(|d| d.press("down"));
        assert_eq!(caret(&world), second, "Down comes back to the second");
        world.gesture(|d| d.type_text("X"));
        let note = editor_text(&world, "notebook.tile.n.editor");
        assert!(
            note.contains(&format!("{lead}X`cargo-mutants"))
                || note.contains(&format!("{lead}`Xcargo-mutants")),
            "a press where the second line starts puts the caret before the name: {note}"
        );
    }
    assert!(wrapped > 1, "some lines wrap before the name");
}

#[test]
fn unified_markdown_tile_has_no_mode_switch_shares_batch_draft_and_keeps_links_pinned() {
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
    let existing_mark = json!({
        "id": "m-read-1",
        "type": "comment",
        "text": "Earlier note.",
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
    let _drafts = super::agent::serve_annotations_with(&world, vec![existing_mark]);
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
            .is_none()
            && world
                .screen()
                .find(Target::key("tile.m.document.mode.edit"))
                .is_none(),
        "unified markdown tile has no Read | Edit mode switch"
    );
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.editor"))
            .is_some(),
        "plain markdown tile mounts directly in the unified editor"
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

    world.gesture(|d| d.click(Target::key("/knowledge/other.md")));
    world.settle();
    let opened = world.daemon.sent_of("open_markdown");
    assert!(
        opened
            .iter()
            .any(|m| m["path"] == json!(format!("{NOTEBOOK}/knowledge/other.md"))),
        "plain click on root-absolute Notebook link opens via open_markdown: {opened:?}"
    );

    world.gesture(|d| {
        d.click(Target::key("notebook.tile.m.editor.line.0"));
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

    assert!(
        world.daemon.sent_of("desktop_update_tile").is_empty(),
        "no mode toggle update is ever sent"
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
            id: ProfileID::new("work"),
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
    let (back_chord, fwd_chord) = if attn_testkit::platform() == rune::KeyPlatform::Mac {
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
            id: ProfileID::new("work"),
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
fn pinned_external_markdown_tile_uses_tile_document_write_resolves_links_and_keeps_edit_on_conflict()
 {
    let external_root = "/outside/docs";
    let full = format!("{external_root}/spec.md");
    let conflict = Arc::new(Mutex::new(false));
    let writes: Arc<Mutex<Vec<Value>>> = Default::default();
    let disk = Disk::default();
    let tile = json!({
        "type": "tile",
        "tile_id": "m",
        "tile_kind": "markdown",
        "tile_params": json!({ "path": full }).to_string(),
        "tile_session_id": "s-a",
    });
    let mut world = start_with(&disk, Some(row(vec![pane("a")])));
    let conflict_flag = conflict.clone();
    let writes_seen = writes.clone();
    world.daemon.on("tile_document_write", move |r| {
        writes_seen.lock().unwrap().push(r.clone());
        if *conflict_flag.lock().unwrap() {
            return json!({
                "event": "tile_document_write_result",
                "request_id": r["request_id"],
                "success": true,
                "conflict": true,
                "current_hash": "other-writer-hash",
            });
        }
        let content = r["content"].as_str().unwrap_or("").to_owned();
        json!({
            "event": "tile_document_write_result",
            "request_id": r["request_id"],
            "success": true,
            "conflict": false,
            "hash": hash(&content),
        })
    });
    arrange(&mut world, row(vec![pane("a"), tile]), 2);
    let initial = "# Spec\n\n[readme](../README.md)\n[script](./script.sh)\n";
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: full.clone(),
        content: initial.into(),
        hash: Some("h-init".into()),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();

    assert!(world.daemon.sent_of("fs_watch").is_empty());
    assert!(world.daemon.sent_of("fs_read").is_empty());

    let reloaded = "# Spec\n\nReloaded\n[readme](../README.md)\n[script](./script.sh)\n";
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: full.clone(),
        content: reloaded.into(),
        hash: Some("h-reloaded".into()),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();
    assert!(
        shows_line(&world, "Reloaded"),
        "target file change reloads pinned external file"
    );
    assert!(world.daemon.sent_of("tile_document_write").is_empty());
    assert!(world.daemon.sent_of("fs_write").is_empty());

    world.gesture(|d| d.click(Target::key("../README.md")));
    world.settle();
    let opened = world.daemon.sent_of("open_markdown");
    assert_eq!(
        opened.len(),
        1,
        "parent-relative markdown link should call open_markdown once: {opened:?}"
    );
    assert_eq!(opened[0]["path"], json!("/outside/README.md"));

    world.gesture(|d| d.click(Target::key("./script.sh")));
    world.settle();
    assert_eq!(
        world.daemon.sent_of("open_markdown").len(),
        1,
        "non-markdown local script link must not call open_markdown"
    );

    *conflict.lock().unwrap() = true;
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.m.editor"));
        d.press("mod+up");
        d.press("down");
        d.press("down");
        d.press("end");
        d.type_text(" dirty");
    });
    world.advance(Duration::from_secs(1));
    world.settle();
    assert_eq!(writes.lock().unwrap().len(), 1);
    assert_eq!(writes.lock().unwrap()[0]["path"], json!(full));
    assert!(writes.lock().unwrap()[0].get("host").is_none());
    assert_eq!(writes.lock().unwrap()[0]["base_hash"], json!("h-reloaded"));
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.document.conflict"))
            .is_some(),
        "conflict notice shows on hash mismatch"
    );
    assert!(
        writes.lock().unwrap()[0]["content"]
            .as_str()
            .is_some_and(|c| c.contains("Reloaded dirty")),
        "write carried local edit: {:?}",
        writes.lock().unwrap()[0]
    );
    assert!(
        shows_line(&world, "Reloaded dirty"),
        "conflict keeps local edit on screen:\n{}",
        world.screen()
    );

    *conflict.lock().unwrap() = false;
    world.gesture(|d| d.click(Target::key("notebook.tile.m.document.overwrite")));
    world.settle();
    let sent = writes.lock().unwrap();
    assert_eq!(
        sent.len(),
        2,
        "overwrite retries tile_document_write: {sent:?}"
    );
    assert_eq!(sent[1]["base_hash"], json!("other-writer-hash"));
    assert!(sent[1].get("host").is_none());
    drop(sent);
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.document.conflict"))
            .is_none(),
        "conflict clears after overwrite succeeds"
    );
    assert!(world.daemon.sent_of("fs_write").is_empty());
    world.advance(Duration::from_secs(4));
    world.settle();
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
        shows_line(&world, "Body text¹ with named[cache]."),
        "landing away from footnotes keeps them collapsed:\n{}",
        world.screen()
    );
    world.gesture(|d| {
        for _ in 0..9 {
            d.press("right");
        }
    });
    world.settle();
    assert!(
        shows_line(&world, "Body text[^1] with named[cache]."),
        "moving caret onto [^1] reveals only [^1]:\n{}",
        world.screen()
    );
    world.gesture(|d| {
        for _ in 0..15 {
            d.press("right");
        }
    });
    world.settle();
    assert!(
        shows_line(&world, "Body text¹ with named[^cache]."),
        "moving caret onto [^cache] reveals only [^cache]:\n{}",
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

    let struck: Vec<_> = world.struck().into_iter().map(|(text, _)| text).collect();
    assert!(
        struck.iter().any(|t| t == "Gamma sentence."),
        "deletion mark paints inline strikethrough: {struck:?}"
    );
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
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: full.clone(),
        content: body.into(),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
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
    let struck: Vec<_> = world.struck();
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

    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.table.15.raw")));
    world.settle();
    assert!(
        world
            .runtime()
            .elements()
            .iter()
            .all(|e| e.key.as_deref() != Some("notebook.tile.m.editor.table.15.grid-view"))
            && shows_line(&world, "| Component | Notes |")
            && shows_line(&world, "| --- | --- |"),
        "clicking collapsed raw markdown toggle opens raw pipe rows directly:\n{}",
        world.screen()
    );
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.tile.m.editor")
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
    let tile_params = json!({ "host": host, "path": path }).to_string();
    let disk = Disk::with(&[]);
    let tile = json!({
        "type": "tile",
        "tile_id": "m",
        "tile_kind": "markdown",
        "tile_params": tile_params,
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

    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.editor"))
            .is_some(),
        "outpost markdown tile mounts directly in the unified editor without a mode switch"
    );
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

#[test]
fn unified_editor_supports_copy_code_collapsible_details_and_readonly_review_tiles() {
    let body = "\
# Parity

```rust
let answer = 42;
```

<details>
<summary>Show design</summary>

Inside details body.

</details>

---
";
    let disk = Disk::default();
    let plain = json!({
        "type": "tile",
        "tile_id": "m",
        "tile_kind": "markdown",
        "tile_params": json!({ "path": "/work/a/parity.md" }).to_string(),
        "tile_session_id": "s-a",
    });
    let review = json!({
        "type": "tile",
        "tile_id": "r",
        "tile_kind": "markdown",
        "tile_params": json!({ "path": "/work/a/review.md" }).to_string(),
        "tile_session_id": "s-a",
    });
    let mut world = start_with(&disk, Some(row(vec![pane("a"), plain, review])));
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: "/work/a/parity.md".into(),
        content: body.into(),
        hash: Some("h-1".into()),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "r".into(),
        tile_kind: "markdown".into(),
        path: "/work/a/review.md".into(),
        content: "---\nattn: review\n---\n# Review\n".into(),
        review: Some(attn_protocol::ReviewBundle::default()),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();

    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.r.editor"))
            .is_none(),
        "review bundle tiles stay read-only without mounting an editor"
    );

    world.gesture(|d| d.click(Target::role("button").name("Copy code")));
    world.settle();
    assert_eq!(
        world.clipboard.text().map(|t| t.to_string()).as_deref(),
        Some("let answer = 42;"),
        "Copy code copies raw code contents"
    );
    assert!(
        !shows_line(&world, "```rust"),
        "Copy code must not expand the collapsed code block"
    );
    assert!(
        world
            .screen()
            .find(Target::role("button").name("Copied!"))
            .is_some(),
        "Copy code flips to copied state:\n{}",
        world.screen()
    );
    world.advance(Duration::from_secs(3));
    world.settle();

    let summary = Target::role("button").name("Show design");
    assert!(world.screen().get(summary.clone()).is("collapsed"));
    assert!(
        world
            .screen()
            .find(Target::role("label").name("Inside details body."))
            .is_none()
    );
    world.gesture(|d| d.click(summary.clone()));
    world.settle();
    assert!(world.screen().get(summary.clone()).is("expanded"));
    assert!(
        world
            .screen()
            .find(Target::role("label").name("Inside details body."))
            .is_some()
    );

    world.gesture(|d| {
        d.click(Target::key("notebook.tile.m.editor.line.0"));
        d.press("end");
        d.type_text("!");
    });
    world.settle();
    assert!(
        world.screen().get(summary).is("expanded"),
        "editing above a <details> block preserves its open fold state"
    );

    world.gesture(|d| d.click(Target::role("button").name("Edit disclosure")));
    world.settle();
    assert!(
        shows_line(&world, "<details>"),
        "clicking hover Edit disclosure button enters raw <details> source:\n{}",
        world.screen()
    );

    world.gesture(|d| {
        d.press("shift+end");
        d.press("escape");
    });
    world.settle();
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.tile.m.editor"),
        "first Escape collapses selection while keeping editor focus"
    );
    world.gesture(|d| d.press("escape"));
    world.settle();
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.tile.m.editor"),
        "second Escape closes the open <details> block while keeping editor focus"
    );
    assert!(
        !shows_line(&world, "<details>"),
        "second Escape returns <details> to its rendered disclosure:\n{}",
        world.screen()
    );
    world.gesture(|d| d.press("escape"));
    world.settle();
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("tile.m.document"),
        "third Escape blurs tile editor back to reading"
    );
    world.advance(Duration::from_secs(4));
    world.settle();
    assert!(world.runtime_is_at_rest());
}

#[test]
fn cursor_walk_and_selection_keep_table_width_blank_lines_and_sibling_code_spans_steady() {
    let source = concat!(
        "Run `alpha` then `beta` now.\n",
        "\n",
        "## Matrix\n",
        "\n",
        "| Col A | Col B | Col C | Col D |\n",
        "| --- | --- | --- | --- |\n",
        "| long cell value one | long cell value two | long cell value three | long cell value four |\n",
        "\n",
        "Below table words to select cleanly.\n",
        "\n",
        "```rust\n",
        "fn stable() -> bool { true }\n",
        "```\n",
    );
    let path = "/repo/steady.md";
    let disk = Disk::default();
    let plain = json!({
        "type": "tile",
        "tile_id": "m",
        "tile_kind": "markdown",
        "tile_params": json!({ "path": path }).to_string(),
        "tile_session_id": "s-a",
    });
    let mut world = start_in(
        &disk,
        Some(row(vec![plain])),
        Window {
            size: (1900.0, 900.0),
            text: 1.0,
        },
    );
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: path.into(),
        content: source.into(),
        hash: Some("h-steady".into()),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();
    let el_rect = |w: &World, pred: &dyn Fn(&str) -> bool| -> [f32; 4] {
        w.runtime()
            .elements()
            .iter()
            .find(|e| e.key.as_deref().is_some_and(pred) && e.rect[2] > 0.0)
            .expect("matching visible element")
            .rect
    };

    let table_before = el_rect(&world, &|k| k.ends_with(".table"));
    assert!(
        table_before[2] > attn_ui::system::WRITTEN_MEASURE + 100.0,
        "table starts wider than prose measure: {table_before:?}"
    );
    let below_before = el_rect(&world, &|k| k == "notebook.tile.m.editor.line.8");
    let heading_label_before = world
        .screen()
        .bounds(Target::role("label").name("Matrix"))
        .expect("Matrix heading label bounds");

    world.gesture(|d| {
        d.click_at((below_before[0] + 4.0, below_before[1] + 8.0));
        d.press("shift+right");
        d.press("shift+right");
        d.press("shift+right");
        d.press("shift+right");
    });
    world.settle();
    let table_selected = el_rect(&world, &|k| k.ends_with(".table"));
    let below_selected = el_rect(&world, &|k| k == "notebook.tile.m.editor.line.8");
    let chip = el_rect(&world, &|k| k == "notebook.tile.m.editor.delete-chip");
    let refine = el_rect(&world, &|k| k == "notebook.tile.m.editor.refine.button");
    assert!(
        chip[0] < below_selected[0] + below_selected[2]
            && refine[1] + refine[3] <= below_selected[1]
            && below_selected[1] - (refine[1] + refine[3]) <= 40.0,
        "unified selection pill must float adjacent above the cursor: refine={refine:?} chip={chip:?} row={below_selected:?}"
    );
    assert!(
        (table_before[2] - table_selected[2]).abs() <= 0.5,
        "selecting below table must keep table width steady: before={table_before:?} after={table_selected:?}"
    );
    assert!(
        (below_before[1] - below_selected[1]).abs() <= 0.5,
        "selecting below table must not jump the row vertically: before={below_before:?} after={below_selected:?}"
    );

    let line0 = el_rect(&world, &|k| k == "notebook.tile.m.editor.line.0");
    world.gesture(|d| {
        d.click_at((line0[0] + 1.0, line0[1] + 8.0));
        d.press("home");
    });
    world.settle();
    assert!(shows_line(&world, "Run alpha then beta now."));
    world.gesture(|d| {
        for _ in 0..4 {
            d.press("right");
        }
    });
    world.settle();
    assert!(shows_line(&world, "Run `alpha` then beta now."));
    world.gesture(|d| {
        for _ in 0..13 {
            d.press("right");
        }
    });
    world.settle();
    assert!(shows_line(&world, "Run alpha then `beta` now."));

    world.gesture(|d| d.press("down"));
    world.settle();
    let heading_label_on_blank = world
        .screen()
        .bounds(Target::role("label").name("Matrix"))
        .expect("Matrix heading label bounds on blank line");
    assert!(
        (heading_label_before[1] - heading_label_on_blank[1]).abs() <= 0.5,
        "stepping onto blank line above heading must not bounce heading: before={heading_label_before:?} after={heading_label_on_blank:?}"
    );
    let table_on_blank = el_rect(&world, &|k| k.ends_with(".table"));
    assert!(
        (table_before[1] - table_on_blank[1]).abs() <= 0.5,
        "stepping onto blank line above heading must not shift table vertically: before={table_before:?} after={table_on_blank:?}"
    );

    let header_raw = "| Col A | Col B | Col C | Col D |";
    world.gesture(|d| {
        d.press("down");
        d.press("down");
        d.press("down");
    });
    world.settle();
    assert!(
        !shows_line(&world, header_raw),
        "arrowing onto a table keeps it rendered until Enter"
    );
    world.gesture(|d| d.press("enter"));
    world.settle();
    assert!(
        world
            .runtime()
            .elements()
            .iter()
            .any(|e| e.key.as_deref().is_some_and(|k| k.ends_with(".grid-view"))),
        "Enter opens the selected table in the inline grid editor"
    );
    world.gesture(|d| d.press("escape"));
    world.settle();
    assert!(
        world
            .runtime()
            .elements()
            .iter()
            .all(|e| e.key.as_deref().is_none_or(|k| !k.ends_with(".grid-view")))
            && !shows_line(&world, header_raw),
        "Escape closes the table grid back to its rendered display"
    );
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.tile.m.editor")
    );
    world.advance(Duration::from_secs(1));
    world.settle();
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_comment_box_shows_whole_beside_its_line_and_leaves_the_document_where_it_was() {
    const BOX: &str = "notebook.tile.m.comment";
    const EDITOR: &str = "notebook.tile.m.editor";
    const FIELD: &str = "notebook.tile.m.comment.field";
    const SCROLL: &str = "notebook.tile.m.scroll";
    let path = "/repo/long.md";
    let source: String = (0..100)
        .map(|n| format!("Paragraph {n} of a long plan.\n\n"))
        .collect();
    let content = |source: String| attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: path.into(),
        content: source,
        ..attn_protocol::DesktopTileContentMessage::new()
    };
    let bounds = |world: &World, key: &str| world.screen().bounds(Target::key(key));
    let focused = |world: &World| world.screen().focused().and_then(|n| n.key);
    let shows_whole = |world: &World, key: &str| {
        let [_, top, _, height] = bounds(world, key).unwrap_or_else(|| panic!("no {key}"));
        let [_, view_top, _, view_height] = bounds(world, SCROLL).expect("the document's view");
        top >= view_top && top + height <= view_top + view_height
    };
    for (line, height, closing) in [
        (2, 900.0, "escape"),
        (90, 900.0, "escape"),
        (90, 900.0, "enter"),
        (198, 900.0, "escape"),
        (90, 400.0, "escape"),
    ] {
        let case = format!("line {line} in a window {height} tall, closed with {closing}");
        let plan = json!({
            "type": "tile",
            "tile_id": "m",
            "tile_kind": "markdown",
            "tile_params": json!({ "path": path }).to_string(),
            "tile_session_id": "s-a",
        });
        let mut world = start_with(&Disk::default(), Some(row(vec![plan])));
        world.resize((1600.0, height));
        world.daemon.emit(content(source.clone()));
        world.settle();
        let line_key = format!("notebook.tile.m.editor.line.{line}");
        let middle = line_key.clone();
        world.gesture(|d| {
            d.update(move |_, tx| {
                tx.instant();
                tx.scroll_center(middle);
            })
        });
        world.settle();
        let shown = bounds(&world, &line_key);
        world.gesture(|d| {
            d.click(Target::key(line_key.as_str()));
            d.press("home");
            d.press("shift+end");
        });
        world.settle();
        let selected = bounds(&world, &line_key);
        assert_eq!(selected, shown, "pressing its line: {case}");

        world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.comment-chip")));
        world.settle();
        assert_eq!(
            world.screen().focused().and_then(|n| n.key).as_deref(),
            Some(FIELD)
        );
        let opened = bounds(&world, &line_key);
        if height > 400.0 {
            assert_eq!(opened, selected, "opening moves nothing: {case}");
        }
        assert!(shows_whole(&world, BOX), "the whole box opens: {case}");
        assert!(shows_whole(&world, &line_key), "beside its line: {case}");

        world.gesture(|d| {
            for _ in 0..12 {
                d.type_text("more words");
                d.press("shift+enter");
            }
        });
        world.settle();
        assert_eq!(bounds(&world, &line_key), opened, "typing: {case}");
        assert!(shows_whole(&world, BOX), "the box grows in view: {case}");

        world.daemon.emit(content(format!(
            "{}{source}",
            "Added above.\n\n".repeat(12)
        )));
        world.settle();
        world.advance(Duration::from_secs(1));
        assert_eq!(bounds(&world, &line_key), opened, "an update: {case}");
        assert!(shows_whole(&world, BOX), "the box after an update: {case}");

        world.gesture(|d| d.press(closing));
        world.settle();
        assert!(bounds(&world, BOX).is_none(), "the box closes: {case}");
        assert_eq!(bounds(&world, &line_key), opened, "closing: {case}");
        world.gesture(|d| d.press("mod+f"));
        world.settle();
        assert_ne!(focused(&world).as_deref(), Some(EDITOR), "find: {case}");
        world.gesture(|d| d.press("escape"));
        world.settle();
        assert_eq!(focused(&world).as_deref(), Some(EDITOR), "find: {case}");
        assert_eq!(bounds(&world, &line_key), opened, "find: {case}");
        world.advance(Duration::from_secs(1));
        assert!(world.runtime_is_at_rest(), "{case}");
    }
}

#[test]
fn a_comment_on_part_of_a_long_paragraph_scrolls_only_when_its_words_are_out_of_view() {
    const EDITOR: &str = "notebook.tile.m.editor";
    const SCROLL: &str = "notebook.tile.m.scroll";
    let path = "/repo/long.md";
    let source: String = (0..60)
        .map(|n| format!("Paragraph {n} {}\n\n", "of a long plan ".repeat(70)))
        .collect();
    let bounds = |world: &World, key: &str| world.screen().bounds(Target::key(key));
    let line = format!("{EDITOR}.line.40");
    let open = || {
        let plan = json!({
            "type": "tile",
            "tile_id": "m",
            "tile_kind": "markdown",
            "tile_params": json!({ "path": path }).to_string(),
            "tile_session_id": "s-a",
        });
        let mut world = start_with(&Disk::default(), Some(row(vec![plan])));
        world.resize((1600.0, 900.0));
        world.daemon.emit(attn_protocol::DesktopTileContentMessage {
            desktop_id: DESKTOP.into(),
            tile_id: "m".into(),
            tile_kind: "markdown".into(),
            path: path.into(),
            content: source.clone(),
            ..attn_protocol::DesktopTileContentMessage::new()
        });
        world.settle();
        let middle = line.clone();
        world.gesture(|d| {
            d.update(move |_, tx| {
                tx.instant();
                tx.scroll_center(middle);
            })
        });
        world.settle();
        world
    };
    let scroll_by = |world: &mut World, by: f32| {
        let [x, y, w, h] = bounds(world, SCROLL).expect("the document's view");
        world.gesture(|d| d.runtime.wheel(x + w / 2.0, y + h / 2.0, by));
        world.settle();
        world.advance(Duration::from_secs(2));
    };
    let select_row = |world: &mut World, y: f32| {
        let x = bounds(world, &line).expect("the paragraph")[0];
        world.gesture(|d| {
            d.drag_from((x + 4.0, y), (x + 120.0, y));
            d.release((x + 120.0, y));
        });
        world.settle();
    };
    let shows_box_beside = |world: &World, row_y: f32| {
        let [_, view_top, _, view_h] = bounds(world, SCROLL).expect("the document's view");
        let [_, top, _, height] = bounds(world, "notebook.tile.m.comment").expect("the box");
        let gap = (row_y - (top + height)).abs().min((top - row_y).abs());
        assert!(
            top >= view_top && top + height <= view_top + view_h,
            "whole"
        );
        assert!(
            gap <= 40.0,
            "box {top}+{height} beside the words at {row_y}"
        );
    };

    for past_top in [true, false] {
        let mut world = open();
        let [_, view_top, _, view_h] = bounds(&world, SCROLL).unwrap();
        let [_, top, _, height] = bounds(&world, &line).unwrap();
        let edge = if past_top {
            view_top
        } else {
            view_top + view_h
        };
        scroll_by(&mut world, edge - (top + height / 2.0));
        let cut = bounds(&world, &line).unwrap();
        assert!(cut[1] < edge && cut[1] + cut[3] > edge, "{cut:?} at {edge}");
        let row_y = if past_top {
            cut[1] + cut[3] - 12.0
        } else {
            cut[1] + 12.0
        };
        select_row(&mut world, row_y);
        assert_eq!(bounds(&world, &line), Some(cut));
        world.gesture(|d| d.click(Target::key(format!("{EDITOR}.comment-chip"))));
        world.settle();
        assert_eq!(bounds(&world, &line), Some(cut), "past the top: {past_top}");
        shows_box_beside(&world, row_y);
    }

    for away in [6000.0, -6000.0] {
        let mut world = open();
        let row_y = bounds(&world, &line).unwrap()[1] + 12.0;
        select_row(&mut world, row_y);
        scroll_by(&mut world, away);
        assert!(bounds(&world, &line).is_none(), "scrolled {away} away");
        world.gesture(|d| d.press("mod+alt+/"));
        world.settle();
        world.advance(Duration::from_secs(1));
        let shown = bounds(&world, &line).expect("the paragraph comes back");
        shows_box_beside(&world, shown[1] + 12.0);
        assert!(world.runtime_is_at_rest());
    }
}

#[test]
fn floating_pill_waits_for_release_comment_anchors_inline_and_non_live_doc_refines() {
    let source =
        "Context before.\n\nMake this verbose sentence much shorter right now.\n\nContext after.\n";
    let path = "/repo/plain.md";
    let disk = Disk::default();
    let plain = json!({
        "type": "tile",
        "tile_id": "m",
        "tile_kind": "markdown",
        "tile_params": json!({ "path": path }).to_string(),
        "tile_session_id": "s-a",
    });
    let mut world = start_with(&disk, Some(row(vec![plain])));
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: path.into(),
        content: source.into(),
        hash: Some("h-plain".into()),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();
    world.daemon.on("document_refine", |_| Vec::<Value>::new());
    let el_rect = |w: &World, key: &str| -> Option<[f32; 4]> {
        w.runtime()
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some(key) && e.rect[2] > 0.0)
            .map(|e| e.rect)
    };
    let line0 = el_rect(&world, "notebook.tile.m.editor.line.0").expect("line 0 rect");
    let y0 = line0[1] + line0[3] / 2.0;
    world.gesture(|d| {
        d.click_at((line0[0] + 2.0, y0));
        d.press("home");
        d.press("shift+end");
    });
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.comment-chip")));
    world.settle();
    assert!(
        el_rect(&world, "notebook.tile.m.comment").is_some(),
        "top-of-document selection pill stays clickable and opens inline comment popover"
    );
    world.gesture(|d| {
        d.press("escape");
        d.press("escape");
    });
    world.settle();

    let line = el_rect(&world, "notebook.tile.m.editor.line.2").expect("target line rect");
    let y = line[1] + line[3] / 2.0;
    let drag_end_x = line[0] + 120.0;

    world.gesture(|d| {
        d.runtime.pointer_down(line[0] + 2.0, y);
        d.runtime.pointer_move(drag_end_x, y);
    });
    world.settle();
    assert!(
        el_rect(&world, "notebook.tile.m.editor.refine.button").is_none(),
        "selection pill stays hidden while dragging before pointer release"
    );

    world.gesture(|d| d.runtime.pointer_up(drag_end_x, y));
    world.settle();
    let pill = el_rect(&world, "notebook.tile.m.editor.refine")
        .expect("selection pill appears after pointer release on non-live document");
    let pill_gap_above = (line[1] - (pill[1] + pill[3])).abs();
    let pill_gap_below = (pill[1] - (line[1] + line[3])).abs();
    assert!(
        pill_gap_above.min(pill_gap_below) <= 16.0,
        "selection pill sits adjacent to the selected line: pill={pill:?} line={line:?}"
    );
    let pill_center_x = pill[0] + pill[2] / 2.0;
    assert!(
        (pill_center_x - drag_end_x).abs() <= pill[2] * 0.75,
        "selection pill centers horizontally near drag endpoint {drag_end_x}: pill={pill:?}"
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.comment-chip")));
    world.settle();
    let comment_box = el_rect(&world, "notebook.tile.m.comment").expect("inline comment popover");
    let comment_gap_above = (line[1] - (comment_box[1] + comment_box[3])).abs();
    let comment_gap_below = (comment_box[1] - (line[1] + line[3])).abs();
    assert!(
        comment_gap_above.min(comment_gap_below) <= 16.0,
        "comment popover anchors directly beside the selected line: comment={comment_box:?} line={line:?}"
    );

    world.gesture(|d| d.click_at((line0[0] + 2.0, y0)));
    world.settle();
    assert!(
        el_rect(&world, "notebook.tile.m.comment").is_none(),
        "clicking outside an empty inline comment popover closes it"
    );

    world.gesture(|d| {
        d.click_at((line[0] + 2.0, y));
        d.press("home");
        d.press("shift+end");
    });
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.comment-chip")));
    world.settle();
    world.gesture(|d| {
        d.type_text("keep draft");
        d.click_at((line0[0] + 2.0, y0));
    });
    world.settle();
    assert!(
        el_rect(&world, "notebook.tile.m.comment").is_some(),
        "clicking outside a non-empty inline comment popover keeps the draft open"
    );
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.m.comment.field"));
        d.press("tab");
        d.press("escape");
    });
    world.settle();
    assert!(
        el_rect(&world, "notebook.tile.m.comment").is_none()
            && shows_line(&world, "Make this verbose sentence much shorter right now."),
        "escape from a focused comment popover button closes the popover without editing text"
    );

    world.gesture(|d| {
        d.click_at((line[0] + 2.0, y));
        d.press("home");
        d.press("shift+end");
    });
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.refine.button")));
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.refine.tighten")));
    world.settle();

    let reqs = world.daemon.sent_of("document_refine");
    assert_eq!(
        reqs.len(),
        1,
        "non-live tile sends stateless document_refine"
    );
    assert!(world.daemon.sent_of("live_doc_refine").is_empty());
    assert_eq!(reqs[0]["action"], "tighten");
    assert!(reqs[0].get("ask").is_none());
    assert_eq!(reqs[0]["before"], "Context before.");
    assert_eq!(
        reqs[0]["passage"],
        "Make this verbose sentence much shorter right now."
    );
    assert_eq!(reqs[0]["after"], "Context after.");
    let req1 = reqs[0]["request_id"].as_str().expect("req1 id").to_owned();

    world.gesture(|d| {
        d.click_at((line0[0] + 2.0, y0));
        d.press("home");
        d.type_text("Prefix ");
    });
    world.settle();
    world.daemon.emit(json!({
        "event": "document_refine_result",
        "request_id": req1,
        "ok": true,
        "alternatives": ["Shorten this sentence."],
    }));
    world.settle();

    let find_card = |w: &World| {
        w.runtime().elements().iter().find_map(|e| {
            e.key
                .as_deref()
                .filter(|k| {
                    k.starts_with("notebook.tile.m.editor.suggestion.")
                        && k.matches('.').count() == 5
                })
                .map(str::to_owned)
        })
    };
    let card_key = find_card(&world).expect("local refine suggestion card");
    world.gesture(|d| {
        d.click(Target::key(&card_key));
        d.press("tab");
    });
    world.settle();
    assert!(
        shows_line(&world, "Prefix Context before.")
            && shows_line(&world, "Shorten this sentence."),
        "accepting pending local refine shifts across edits typed above without corrupting them"
    );
    world.advance(Duration::from_secs(1));
    world.settle();
    let writes = world.daemon.sent_of("tile_document_write");
    assert!(
        writes.iter().any(|w| {
            w["content"].as_str().is_some_and(|c| {
                c.contains("Prefix Context before.") && c.contains("Shorten this sentence.")
            })
        }),
        "accepted non-live refine persists via tile_document_write: {writes:?}"
    );

    let line2 = el_rect(&world, "notebook.tile.m.editor.line.2").expect("updated line 2 rect");
    let y2 = line2[1] + line2[3] / 2.0;
    world.gesture(|d| {
        d.click_at((line2[0] + 2.0, y2));
        d.press("home");
        d.press("shift+end");
    });
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.refine.button")));
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.refine.clarify")));
    world.settle();
    let req2 = world.daemon.sent_of("document_refine")[1]["request_id"]
        .as_str()
        .expect("req2 id")
        .to_owned();

    world.gesture(|d| {
        d.click_at((line2[0] + 2.0, y2));
        d.press("home");
        d.press("right");
        d.type_text("!");
    });
    world.settle();
    let card2 = find_card(&world).expect("second local refine card");
    world.gesture(|d| d.click(Target::key(format!("{card2}.retry"))));
    world.settle();
    let reqs = world.daemon.sent_of("document_refine");
    assert_eq!(
        reqs.len(),
        3,
        "retrying stale local refine dispatches a new request"
    );
    let req3 = reqs[2]["request_id"].as_str().expect("req3 id").to_owned();

    world.daemon.emit(json!({
        "event": "document_refine_result",
        "request_id": req2,
        "ok": true,
        "alternatives": ["STALE REPLY MUST BE IGNORED"],
    }));
    world.settle();
    assert!(
        el_rect(&world, &format!("{card2}.accept")).is_none(),
        "late superseded reply must not flip a retried card ready"
    );

    world.daemon.emit(json!({
        "event": "document_refine_result",
        "request_id": req3,
        "ok": false,
        "error": "provider failed",
    }));
    world.settle();
    assert!(
        world.runtime().elements().iter().any(|e| {
            e.label
                .as_deref()
                .or(e.text.as_deref())
                .is_some_and(|s| s.contains("provider failed"))
        }),
        "failed local refine surfaces its error instead of staying pending"
    );

    world.gesture(|d| d.click(Target::key(format!("{card2}.dismiss"))));
    world.settle();
    assert!(find_card(&world).is_none());
    assert!(world.daemon.sent_of("live_doc_suggestion").is_empty());
    world.advance(Duration::from_secs(1));
    world.settle();
    assert!(world.runtime_is_at_rest());
}

#[test]
fn inline_table_grid_edits_navigates_mutates_toggles_raw_and_undoes() {
    let source = "Above table.\n\n| Service | Owner |\n| --- | --- |\n| api | ada |\n| web | lin |\n\nBelow table.\n";
    let path = "/repo/grid.md";
    let disk = Disk::default();
    let tile = json!({
        "type": "tile",
        "tile_id": "m",
        "tile_kind": "markdown",
        "tile_params": json!({ "path": path }).to_string(),
        "tile_session_id": "s-a",
    });
    let mut world = start_in(
        &disk,
        Some(row(vec![tile])),
        Window {
            size: (1400.0, 900.0),
            text: 1.0,
        },
    );
    let _drafts = super::agent::serve_annotations_with(&world, Vec::new());
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: path.into(),
        content: source.into(),
        hash: Some("h-grid".into()),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();
    let el_rect = |w: &World, key: &str| -> Option<[f32; 4]> {
        w.runtime()
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some(key) && e.rect[2] > 0.0)
            .map(|e| e.rect)
    };
    let collapsed =
        el_rect(&world, "notebook.tile.m.editor.line.2.table").expect("collapsed table");
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.line.2")));
    world.settle();
    let grid = el_rect(&world, "notebook.tile.m.editor.table.2.grid-view").expect("inline grid");
    assert!(
        (collapsed[2] - grid[2]).abs() <= 0.5,
        "opening the inline grid preserves table width: collapsed={collapsed:?} grid={grid:?}"
    );
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.tile.m.editor.table.2.cell.0.0")
    );
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.editor.table.2.del-row"))
            .is_some_and(|n| n.states.iter().any(|s| s == "disabled")),
        "delete-row is disabled on the header row"
    );

    world.gesture(|d| {
        d.press("tab");
        d.press("tab");
        d.press("mod+a");
        d.type_text("auth");
        d.press("tab");
        d.press("shift+tab");
        d.press("shift+tab");
        d.press("tab");
        d.press("enter");
        d.press("enter");
        d.type_text("worker");
        d.press("tab");
        d.type_text("kai|ops");
    });
    world.settle();
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.tile.m.editor.table.2.cell.3.1")
    );
    world.gesture(|d| d.press("mod+z"));
    world.settle();
    assert!(
        world
            .runtime()
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some("notebook.tile.m.editor.table.2.cell.3.0"))
            .and_then(|e| e.label.as_deref())
            .is_some_and(|l| l.contains("worker")),
        "rapid typing in adjacent cells splits undo steps so one undo keeps the prior cell"
    );
    world.gesture(|d| d.press("mod+shift+z"));
    world.settle();

    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.table.2.add-row-below")));
    world.settle();
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.tile.m.editor.table.2.cell.4.1")
    );
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.table.2.del-row")));
    world.settle();
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.tile.m.editor.table.2.cell.3.1")
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.table.2.align")));
    world.settle();
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.m.editor.table.2.add-col"));
        d.type_text("Notes");
    });
    world.settle();
    assert!(el_rect(&world, "notebook.tile.m.editor.table.2.cell.3.2").is_some());
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.table.2.del-col")));
    world.settle();
    assert!(el_rect(&world, "notebook.tile.m.editor.table.2.cell.3.2").is_none());
    world.gesture(|d| d.press("mod+z"));
    world.settle();
    assert!(el_rect(&world, "notebook.tile.m.editor.table.2.cell.3.2").is_some());
    world.gesture(|d| {
        d.press("mod+z");
        d.press("mod+z");
    });
    world.settle();
    assert!(
        el_rect(&world, "notebook.tile.m.editor.table.2.cell.3.2").is_none(),
        "undo inside grid reverts deleted column, typed text, and added column"
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.table.2.raw")));
    world.settle();
    assert!(
        world
            .runtime()
            .elements()
            .iter()
            .any(|e| e.text.as_deref().is_some_and(|s| s.contains("auth")))
            && world
                .runtime()
                .elements()
                .iter()
                .any(|e| e.text.as_deref().is_some_and(|s| s.contains(r"kai\|ops")))
            && world
                .runtime()
                .elements()
                .iter()
                .any(|e| e.text.as_deref().is_some_and(|s| s.contains(":------:"))),
        "raw markdown view reflects edited cell, escaped pipe, and centered alignment:\n{}",
        world.screen()
    );
    let raw_text = world
        .runtime()
        .elements()
        .iter()
        .find(|e| e.text.as_deref().is_some_and(|s| s.contains("Service")))
        .map(|e| e.rect)
        .expect("raw table header text rect");
    assert!(
        (raw_text[2] - collapsed[2]).abs() <= 2.0,
        "raw table text row preserves full table width: raw={raw_text:?} collapsed={collapsed:?}"
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.table.2.grid")));
    world.settle();
    world.gesture(|d| d.press("up"));
    world.settle();
    assert!(
        el_rect(&world, "notebook.tile.m.editor.table.2.grid-view").is_none(),
        "pressing Up from header row exits the inline grid"
    );
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.tile.m.editor")
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.line.2")));
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.table.2.cell.3.1")));
    world.settle();
    world.gesture(|d| d.press("down"));
    world.settle();
    assert!(
        el_rect(&world, "notebook.tile.m.editor.table.2.grid-view").is_none(),
        "pressing Down from last row exits the inline grid"
    );
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.tile.m.editor")
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.line.2")));
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.table.2.cell.3.1")));
    world.settle();
    world.gesture(|d| d.press("mod+a"));
    world.settle();
    assert!(
        el_rect(&world, "notebook.tile.m.editor.refine.button").is_some()
            && el_rect(&world, "notebook.tile.m.editor.comment-chip").is_some(),
        "selecting text inside an already-focused grid cell reveals the floating selection pill"
    );
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.delete-chip")));
    world.settle();
    assert!(
        el_rect(&world, "notebook.tile.m.editor.refine.button").is_none(),
        "queuing a deletion clears the in-cell selection and dismisses the pill"
    );
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.tile.m.editor.table.2.cell.3.1"),
        "queuing a mark restores focus to the active grid cell"
    );
    let saved_marks = world.daemon.sent_of("markdown_annotations_save");
    assert!(
        saved_marks
            .last()
            .and_then(|m| m["upserts"].as_array())
            .and_then(|a| a.last())
            .and_then(|m| m["anchor"]["exact"].as_str())
            .is_some_and(|exact| exact.contains("kai|ops")),
        "in-cell deletion anchor captures the exact cell text: {saved_marks:?}"
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.line.0")));
    world.settle();
    assert!(
        el_rect(&world, "notebook.tile.m.editor.table.2.grid-view").is_none(),
        "clicking prose outside the table closes the inline grid"
    );

    world.advance(Duration::from_secs(1));
    world.settle();
    let writes = world.daemon.sent_of("tile_document_write");
    assert!(
        writes.iter().any(|w| {
            w["content"].as_str().is_some_and(|c| {
                c.contains("auth") && c.contains("worker") && c.contains(r"kai\|ops")
            })
        }),
        "table edits persist aligned GFM via tile_document_write: {writes:?}"
    );
    world
        .daemon
        .emit(attn_protocol::TileDocumentWriteResultMessage {
            request_id: writes
                .last()
                .and_then(|w| w["request_id"].as_str())
                .map(str::to_owned),
            success: true,
            hash: Some("h-grid-2".into()),
            ..attn_protocol::TileDocumentWriteResultMessage::new()
        });
    world.settle();

    let long_desc = "This row holds a deliberately long description spanning multiple visual lines in the rendered markdown table so entering inline edit mode must preserve both the narrow ID column and the wrapped multi-line height of the active cell rather than collapsing it to a single horizontally scrolling input line. Adding a second full sentence ensures the text reliably wraps to at least three visual lines even across a wide desktop markdown tile.";
    let link_cell = "[RFC](https://example.com/spec/table-editing)";
    let line_h = attn_ui::system::Reading::Minor.line_height();
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: path.into(),
        content: format!(
            "Above table.\n\n| ID | Description |\n| --- | --- |\n| 1 | {long_desc} |\n| 2 | First line<br>Second line |\n| {link_cell} | Link note |\n\nBelow table.\n"
        ),
        hash: Some("h-grid-multiline".into()),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();
    let collapsed_body_rows = |w: &World| -> Vec<Vec<[f32; 4]>> {
        let mut rects: Vec<[f32; 4]> = w
            .runtime()
            .elements()
            .into_iter()
            .filter(|e| e.role == "cell" && e.rect[2] > 0.0 && e.rect[3] > 0.0)
            .map(|e| e.rect)
            .collect();
        rects.sort_by(|a, b| a[1].total_cmp(&b[1]).then_with(|| a[0].total_cmp(&b[0])));
        let mut rows: Vec<Vec<[f32; 4]>> = Vec::new();
        for rect in rects {
            if let Some(last) = rows.last_mut()
                && (last[0][1] - rect[1]).abs() <= 1.0
            {
                last.push(rect);
            } else {
                rows.push(vec![rect]);
            }
        }
        rows
    };
    let collapsed = collapsed_body_rows(&world);
    assert_eq!(
        collapsed.len(),
        3,
        "collapsed table has 3 body rows: {collapsed:?}"
    );
    let collapsed_r0 = &collapsed[0];
    let collapsed_r1 = &collapsed[1];
    assert_eq!(collapsed_r0.len(), 2, "collapsed row 0 has 2 cells");
    assert!(
        collapsed_r0[0][2] * 4.0 < collapsed_r0[1][2],
        "collapsed table gives narrow ID column far less width than Description: {collapsed_r0:?}"
    );
    assert!(
        collapsed_r0[1][3] >= 3.0 * line_h,
        "collapsed wrapped row is at least 3 lines tall: {collapsed_r0:?}"
    );
    assert!(
        collapsed_r1[1][3] >= 2.0 * line_h,
        "collapsed <br> row is at least 2 lines tall: {collapsed_r1:?}"
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.line.2")));
    world.settle();
    let edit_r1_c0 =
        el_rect(&world, "notebook.tile.m.editor.table.2.cell.1.0").expect("inactive cell 1.0");
    let edit_r1_c1 =
        el_rect(&world, "notebook.tile.m.editor.table.2.cell.1.1").expect("inactive cell 1.1");
    let edit_r2_c1 =
        el_rect(&world, "notebook.tile.m.editor.table.2.cell.2.1").expect("inactive cell 2.1");
    assert!(
        (edit_r1_c0[2] - collapsed_r0[0][2]).abs() <= 4.0
            && (edit_r1_c1[2] - collapsed_r0[1][2]).abs() <= 4.0,
        "edit mode preserves collapsed column widths: collapsed={collapsed_r0:?} edit=[{edit_r1_c0:?}, {edit_r1_c1:?}]"
    );
    assert!(
        (edit_r1_c1[3] - collapsed_r0[1][3]).abs() <= 4.0,
        "inactive wrapped row keeps its collapsed height: collapsed={:?} edit={edit_r1_c1:?}",
        collapsed_r0[1]
    );
    assert!(
        (edit_r2_c1[3] - collapsed_r1[1][3]).abs() <= 4.0,
        "inactive <br> row stays multi-line in edit mode: collapsed={:?} edit={edit_r2_c1:?}",
        collapsed_r1[1]
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.table.2.cell.1.1")));
    world.settle();
    let active_r1_c1 =
        el_rect(&world, "notebook.tile.m.editor.table.2.cell.1.1").expect("active cell 1.1");
    let active_r1_c0 =
        el_rect(&world, "notebook.tile.m.editor.table.2.cell.1.0").expect("sibling cell 1.0");
    assert!(
        active_r1_c1[3] >= 2.5 * line_h,
        "editing a multi-line wrapped cell stays multi-line instead of collapsing to one line: active={active_r1_c1:?} collapsed={:?}",
        collapsed_r0[1]
    );
    assert!(
        (active_r1_c0[3] - collapsed_r0[1][3]).abs() <= 4.0,
        "row height stays steady while editing its tallest cell: sibling={active_r1_c0:?} collapsed={:?}",
        collapsed_r0[1]
    );
    world.gesture(|d| d.press("up"));
    world.settle();
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.tile.m.editor.table.2.cell.1.1"),
        "Up inside a multi-line cell moves across visual lines before leaving the cell"
    );
    for _ in 0..6 {
        world.gesture(|d| d.press("up"));
        world.settle();
        if world.screen().focused().and_then(|n| n.key).as_deref()
            != Some("notebook.tile.m.editor.table.2.cell.1.1")
        {
            break;
        }
    }
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.tile.m.editor.table.2.cell.0.1"),
        "Up from the top visual line moves to the row above"
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.table.2.cell.3.0")));
    world.settle();
    let active_link =
        el_rect(&world, "notebook.tile.m.editor.table.2.cell.3.0").expect("active link cell 3.0");
    assert!(
        active_link[2] > collapsed_r0[0][2] + 100.0,
        "editing a markdown link in a narrow column widens to keep its raw URL visible: active={active_link:?} collapsed={:?}",
        collapsed_r0[0]
    );
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.table.2.cell.1.0")));
    world.settle();
    let restored_col0 =
        el_rect(&world, "notebook.tile.m.editor.table.2.cell.2.0").expect("inactive cell 2.0");
    assert!(
        (restored_col0[2] - collapsed_r0[0][2]).abs() <= 4.0,
        "leaving the link cell restores the narrow rendered column width: restored={restored_col0:?} collapsed={:?}",
        collapsed_r0[0]
    );
    let narrow_id_before =
        el_rect(&world, "notebook.tile.m.editor.table.2.cell.1.0").expect("narrow id cell 1.0");
    world.gesture(|d| d.type_text("0042"));
    world.settle();
    let narrow_id_after =
        el_rect(&world, "notebook.tile.m.editor.table.2.cell.1.0").expect("widened id cell 1.0");
    assert!(
        narrow_id_after[2] > narrow_id_before[2] + 4.0,
        "typing a wider token in a narrow column grows the cell instead of clipping: before={narrow_id_before:?} after={narrow_id_after:?}"
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.table.2.cell.2.1")));
    world.settle();
    let active_br =
        el_rect(&world, "notebook.tile.m.editor.table.2.cell.2.1").expect("active <br> cell");
    assert!(
        active_br[3] >= 2.0 * line_h - 1.0,
        "editing a <br> cell keeps multiple lines: {active_br:?}"
    );
    world.gesture(|d| {
        d.press("shift+enter");
        d.type_text("Third line");
    });
    world.settle();
    let active_br_3 =
        el_rect(&world, "notebook.tile.m.editor.table.2.cell.2.1").expect("3-line <br> cell");
    assert!(
        active_br_3[3] >= active_br[3] + line_h * 0.5,
        "inserting a line break grows the active cell by another line: before={active_br:?} after={active_br_3:?}"
    );
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.line.0")));
    world.settle();
    world.advance(Duration::from_secs(1));
    world.settle();
    let br_writes = world.daemon.sent_of("tile_document_write");
    assert!(
        br_writes
            .last()
            .and_then(|w| w["content"].as_str())
            .is_some_and(|c| c.contains("First line<br>Second line<br>Third line")),
        "line breaks inside a cell serialize as <br>: {br_writes:?}"
    );
    world
        .daemon
        .emit(attn_protocol::TileDocumentWriteResultMessage {
            request_id: br_writes
                .last()
                .and_then(|w| w["request_id"].as_str())
                .map(str::to_owned),
            success: true,
            hash: Some("h-grid-multiline-2".into()),
            ..attn_protocol::TileDocumentWriteResultMessage::new()
        });
    world.settle();

    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.line.2")));
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.table.2.cell.2.1")));
    world.settle();
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: path.into(),
        content: "Above table.\n\n| Service |\n| --- |\n| solo |\n\nBelow table.\n".into(),
        hash: Some("h-grid-3".into()),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.tile.m.editor.table.2.cell.1.0"),
        "remote table shrink clamps focus to the surviving cell"
    );
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: path.into(),
        content: "Above table.\n\nNo longer a table.\n".into(),
        hash: Some("h-grid-4".into()),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();
    assert!(el_rect(&world, "notebook.tile.m.editor.table.2.grid-view").is_none());
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.tile.m.editor"),
        "removing the table delimiter remotely restores focus to the outer editor"
    );
    world.advance(Duration::from_secs(3));
    world.settle();
    assert!(world.runtime_is_at_rest());
}

#[test]
fn solo_opens_without_live_doc_and_collab_drives_rail_threads_and_batch_send() {
    let body = "Intro line.\n\nKeep retry bounded here.\n\nTail line.\n";
    let path = "/srv/repo/plan.md";
    let host = "outpost-far";
    let disk = Disk::default();
    let tile = json!({
        "type": "tile",
        "tile_id": "m",
        "tile_kind": "markdown",
        "tile_params": json!({ "host": host, "path": path }).to_string(),
        "tile_session_id": "s-a",
    });
    let mut world = start_in(
        &disk,
        Some(row(vec![tile])),
        Window {
            size: (1440.0, 900.0),
            text: 1.0,
        },
    );
    world.daemon.on("doc_collab_set", move |req| {
        let active = req["active"].as_bool().unwrap_or(false);
        let policy = req
            .get("policy")
            .and_then(Value::as_str)
            .unwrap_or("suggest_on_yours");
        let collab = if active {
            json!({
                "active": true,
                "profile_id": "work",
                "policy": policy,
                "collaborators": [{ "kind": "agent", "session_id": "s-a", "name": "Agent a" }]
            })
        } else {
            json!({ "active": false })
        };
        json!({
            "event": "doc_collab_result",
            "ok": true,
            "path": req["path"],
            "host": req["host"],
            "collab": collab,
        })
    });
    let quote_start = body.find("retry bounded").unwrap();
    let quote_end = quote_start + "retry bounded".len();
    let rev = Arc::new(Mutex::new(1i64));
    let next_tid = Arc::new(Mutex::new(0u64));
    let opened_reqs = Arc::new(Mutex::new(Vec::<Value>::new()));
    let opened_reqs_hook = opened_reqs.clone();
    world.daemon.on("live_doc_open", move |req| {
        opened_reqs_hook.lock().unwrap().push(req.clone());
        json!({
            "event": "live_doc_snapshot",
            "success": true,
            "doc": "ld-remote",
            "path": path,
            "client": "c1",
            "rev": 1,
            "document": {
                "text": body,
                "suggestions": [{
                    "id": "sug-1",
                    "edit": "ed-1",
                    "author": { "kind": "agent", "session_id": "s-a", "name": "Agent a" },
                    "note": "Pin the retry cap explicitly.",
                    "start": quote_start,
                    "end": quote_end,
                    "asked": "retry bounded",
                    "state": "ready",
                    "alternatives": ["retry capped at 30s"],
                    "mode": "replace"
                }],
                "threads": [{
                    "id": "t-agent",
                    "start": quote_start,
                    "end": quote_end,
                    "quote": "retry bounded",
                    "kind": "question",
                    "messages": [{
                        "id": "m-1",
                        "author": { "kind": "agent", "session_id": "s-a", "name": "Agent a" },
                        "text": "Should we add jitter too?",
                        "created_at": "2026-12-09T12:00:00Z"
                    }]
                }],
                "collab": {
                    "active": true,
                    "profile_id": "work",
                    "policy": "suggest_all",
                    "collaborators": [{ "kind": "agent", "session_id": "s-a", "name": "Agent a" }]
                }
            }
        })
    });
    let thread_acts = Arc::new(Mutex::new(Vec::<Value>::new()));
    let thread_acts_hook = thread_acts.clone();
    world.daemon.on("doc_thread_act", move |req| {
        thread_acts_hook.lock().unwrap().push(req.clone());
        let mut r = rev.lock().unwrap();
        *r += 1;
        let act = req["act"].as_str().unwrap_or("");
        let (entry, tid) = match act {
            "open" => {
                let mut n = next_tid.lock().unwrap();
                *n += 1;
                let id = format!("t-u{}", *n);
                (
                    json!({
                        "rev": *r,
                        "kind": "thread_open",
                        "thread": {
                            "id": id,
                            "start": req["start"].as_i64().unwrap_or(0),
                            "end": req["end"].as_i64().unwrap_or(0),
                            "quote": req["quote"].as_str().unwrap_or(""),
                            "kind": "comment",
                            "messages": [{
                                "id": format!("mu-{}", *n),
                                "author": { "kind": "user" },
                                "text": req["text"].as_str().unwrap_or(""),
                                "created_at": "2026-12-09T12:01:00Z",
                                "pending": true
                            }]
                        }
                    }),
                    Some(id),
                )
            }
            "reply" => {
                let id = req["thread_id"].as_str().unwrap_or("").to_owned();
                (
                    json!({
                        "rev": *r,
                        "kind": "thread_reply",
                        "thread_id": id,
                        "message": {
                            "id": format!("mr-{}", *r),
                            "author": { "kind": "user" },
                            "text": req["text"].as_str().unwrap_or(""),
                            "created_at": "2026-12-09T12:02:00Z",
                            "pending": req["pending"].as_bool().unwrap_or(true)
                        }
                    }),
                    Some(id),
                )
            }
            "resolve" => {
                let id = req["thread_id"].as_str().unwrap_or("").to_owned();
                (
                    json!({
                        "rev": *r,
                        "kind": "thread_resolve",
                        "thread_id": id,
                        "resolved": req["resolved"].as_bool().unwrap_or(false)
                    }),
                    Some(id),
                )
            }
            _ => (
                json!({
                    "rev": *r,
                    "kind": "threads_publish"
                }),
                None,
            ),
        };
        let mut ack = json!({ "event": "doc_thread_act_result", "ok": true, "delivered": 1 });
        if let Some(tid) = tid {
            ack["thread_id"] = json!(tid);
        }
        vec![
            json!({
                "event": "live_doc_ops",
                "doc": "ld-remote",
                "client": "c1",
                "entries": [entry]
            }),
            ack,
        ]
    });

    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        host: Some(host.into()),
        path: path.into(),
        content: body.into(),
        hash: Some("h-remote-1".into()),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();

    assert!(
        opened_reqs.lock().unwrap().is_empty(),
        "outpost markdown tile stays in Solo mode with no live_doc_open until Collab starts"
    );
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.collab.rail"))
            .is_none()
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.collab.button")));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.collab.menu"))
            .is_some(),
        "clicking + Collab opens the popover"
    );
    world.gesture(|d| d.press("escape"));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.collab.menu"))
            .is_none(),
        "Escape dismisses a newly opened Collab popover"
    );
    world.gesture(|d| d.click(Target::key("notebook.tile.m.collab.button")));
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.m.collab.button")));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.collab.menu"))
            .is_none(),
        "clicking + Collab again toggles the popover closed without immediately reopening"
    );
    world.gesture(|d| d.click(Target::key("notebook.tile.m.collab.button")));
    world.settle();
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.m.collab.policy.suggest_all"));
        d.click(Target::key("notebook.tile.m.collab.start"));
    });
    world.settle();
    let set_reqs = world.daemon.sent_of("doc_collab_set");
    assert_eq!(set_reqs.len(), 1);
    assert_eq!(set_reqs[0]["active"], json!(true));
    assert_eq!(set_reqs[0]["collaborators"], json!(["s-a"]));
    assert_eq!(set_reqs[0]["policy"], json!("suggest_all"));

    let opens = opened_reqs.lock().unwrap().clone();
    assert_eq!(opens.len(), 1);
    assert_eq!(opens[0]["path"], json!(path));
    assert_eq!(opens[0]["host"], json!(host));

    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        host: Some(host.into()),
        path: path.into(),
        content: String::new(),
        error: Some("transient bridge hiccup".into()),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();

    let screen = world.screen().to_string();
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.collab.rail"))
            .is_some(),
        "steady collab rail shown:\n{screen}"
    );
    assert!(
        screen.contains("Pin the retry cap explicitly."),
        "suggestion rationale note rendered in rail:\n{screen}"
    );
    assert!(
        screen.contains("Should we add jitter too?"),
        "agent question thread rendered in rail:\n{screen}"
    );
    assert!(
        world
            .screen()
            .find(Target::key("tile.m.document.send.to"))
            .is_none(),
        "solo destination header hides while Collab rail owns delivery"
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.collab.overall-toggle")));
    world.settle();
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("notebook.tile.m.collab.overall-input"),
        "overall-toggle focuses overall-input:\n{}",
        world.screen()
    );
    world.gesture(|d| {
        d.type_text("Double-check rollback.");
        d.press("shift+enter");
        d.type_text("Include staging metrics.");
        d.press("enter");
    });
    world.settle();
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.m.collab.thread.t-agent.reply"));
        d.type_text("Yes, full jitter.");
        d.press("shift+enter");
        d.type_text("Separate breakers too.");
        d.press("enter");
    });
    world.settle();
    assert_eq!(
        world
            .screen()
            .get(Target::key("notebook.tile.m.collab.send"))
            .name
            .as_deref(),
        Some("Send 2"),
        "acts: {:?}",
        *thread_acts.lock().unwrap()
    );
    assert!(
        world.daemon.sent_of("markdown_annotations_save").is_empty(),
        "Collab drafts never spill into Solo markdown annotation drafts"
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.collab.send")));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.collab.send"))
            .is_none(),
        "Send footer clears after batch publish"
    );
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.collab.thread.t-agent"))
            .is_some(),
        "open threads stay visible after publish"
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.collab.thread.t-agent.resolve")));
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.m.collab.resolved-toggle")));
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.m.collab.thread.t-agent.reopen")));
    world.settle();
    let acts: Vec<String> = thread_acts
        .lock()
        .unwrap()
        .iter()
        .map(|a| a["act"].as_str().unwrap_or("").to_owned())
        .collect();
    assert_eq!(acts, vec!["open", "reply", "publish", "resolve", "resolve"]);
    let recorded = thread_acts.lock().unwrap().clone();
    assert_eq!(recorded[0]["base"], json!(1));
    assert_eq!(
        recorded[0]["text"],
        json!("Double-check rollback.\nInclude staging metrics.")
    );
    assert_eq!(
        recorded[1]["text"],
        json!("Yes, full jitter.\nSeparate breakers too.")
    );
    assert_eq!(recorded[3]["resolved"], json!(true));
    assert_eq!(recorded[4]["resolved"], json!(false));

    world.gesture(|d| {
        d.click(Target::key("notebook.tile.m.collab.thread.t-agent.reply"));
        d.type_text("Send this one now.");
    });
    world.settle();
    world.gesture(|d| {
        d.click(Target::key("notebook.tile.m.collab.thread.t-agent.send"));
    });
    world.settle();
    let send_now_req = thread_acts.lock().unwrap().last().cloned().unwrap();
    assert_eq!(send_now_req["act"], json!("reply"));
    assert_eq!(send_now_req["send_now"], json!(true));
    assert_eq!(send_now_req["pending"], json!(false));

    world.gesture(|d| {
        d.click(Target::key("notebook.tile.m.editor.line.0"));
        d.press("home");
        d.press("shift+right");
        d.press("shift+right");
        d.press("shift+right");
        d.press("shift+right");
        d.press("shift+right");
    });
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.m.editor.comment-chip")));
    world.settle();
    assert!(
        world.screen().to_string().contains("Agent a"),
        "Collab inline comment popover addresses active collaborator"
    );
    world.gesture(|d| {
        d.type_text("Inline collab thought.");
        d.press("shift+enter");
        d.type_text("Line two.");
        d.press("enter");
    });
    world.settle();
    assert_eq!(
        thread_acts.lock().unwrap().last().unwrap()["text"],
        json!("Inline collab thought.\nLine two."),
        "Collab inline comment submits multiline text intact"
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("notebook.tile.m.collab.send"))
            .name
            .as_deref(),
        Some("Send 1")
    );
    world.advance(Duration::from_secs(3));
    world.settle();
    assert!(
        world.runtime_is_at_rest(),
        "populated Collab rail stays idle with no pending timer"
    );

    world.gesture(|d| d.click(Target::key("notebook.tile.m.collab.button")));
    world.settle();
    world.gesture(|d| d.click(Target::key("notebook.tile.m.collab.end")));
    world.settle();
    let end_req = world.daemon.sent_of("doc_collab_set").pop().unwrap();
    assert_eq!(end_req["active"], json!(false));
    assert!(end_req.get("collaborators").is_none());
    assert!(end_req.get("policy").is_none());
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.collab.rail"))
            .is_none(),
        "ending Collab collapses the steady rail"
    );
    assert!(
        world
            .screen()
            .find(Target::key("tile.m.document.send.to"))
            .is_some(),
        "Solo destination picker returns after Collab ends"
    );
    assert_eq!(world.daemon.sent_of("live_doc_close").len(), 1);
    world.advance(Duration::from_secs(3));
    world.settle();
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_markdown_tile_gives_the_keyboard_back_to_the_agent_and_keeps_the_text() {
    const PARAGRAPH: &str = "notebook.tile.m.editor.line.0";
    const CELL: &str = "notebook.tile.m.editor.line.2";
    const FIELD: &str = "notebook.tile.m.comment.field";
    const FIND: &str = "notebook.tile.m.editor.find";
    for (spot, holder) in [
        (PARAGRAPH, "notebook.tile.m.editor"),
        (CELL, "notebook.tile.m.editor.table.2.cell.0.0"),
        (FIELD, FIELD),
        (FIND, FIND),
    ] {
        for by_keys in [false, true] {
            if by_keys && spot == PARAGRAPH && !mac() {
                continue;
            }
            let case = format!("{holder}, by keys {by_keys}");
            let plan = json!({
                "type": "tile",
                "tile_id": "m",
                "tile_kind": "markdown",
                "tile_params": json!({ "path": "/repo/grid.md" }).to_string(),
                "tile_session_id": "s-a",
            });
            let tree = row(vec![pane("a"), plan]);
            let mut world = start_with(&Disk::default(), Some(tree.clone()));
            crate::wire::keys::activates_shown_tiles(
                &world.daemon,
                super::profile(),
                super::desktop(tree, 1),
            );
            let _drafts = super::agent::serve_annotations_with(&world, Vec::new());
            world.daemon.emit(attn_protocol::DesktopTileContentMessage {
                desktop_id: DESKTOP.into(),
                tile_id: "m".into(),
                tile_kind: "markdown".into(),
                path: "/repo/grid.md".into(),
                content: "Above table.\n\n| Service | Owner |\n| --- | --- |\n| api | ada |\n\nBelow table.\n".into(),
                hash: Some("h-grid".into()),
                ..attn_protocol::DesktopTileContentMessage::new()
            });
            world.settle();
            let line = if spot == CELL { CELL } else { PARAGRAPH };
            world.gesture(|d| d.click(Target::key(line)));
            world.settle();
            if spot == FIELD {
                world.gesture(|d| {
                    d.press("home");
                    d.press("shift+end");
                });
                world.settle();
                world.gesture(|d| {
                    d.click(Target::key("notebook.tile.m.editor.comment-chip"));
                });
                world.settle();
            }
            if spot == FIND {
                world.gesture(|d| d.press("mod+f"));
                world.settle();
            }
            world.gesture(|d| d.type_text("kept"));
            assert_eq!(
                world.screen().focused().and_then(|n| n.key).as_deref(),
                Some(holder),
                "{case}"
            );

            if by_keys {
                crate::wire::keys::press(&mut world, &Action::TerminalFocusLeft);
            } else {
                world.gesture(|d| d.click(Target::role("group").name("Agent a")));
            }
            world.gesture(|d| d.type_text("hi"));
            let typed: String = world
                .daemon
                .sent_of("pty_input")
                .iter()
                .map(|r| r["data"].as_str().unwrap_or_default().to_owned())
                .collect();
            assert_eq!(typed, "hi", "{case}");
            let kept = if spot == FIELD || spot == FIND {
                spot
            } else {
                "notebook.tile.m.editor"
            };
            let text = world.screen().get(Target::key(kept)).value;
            assert!(
                text.as_deref()
                    .is_some_and(|v| v.contains("kept") && !v.contains("hi")),
                "{case}: {text:?}"
            );
            world.advance(Duration::from_secs(5));
            assert!(world.runtime_is_at_rest(), "{case}");
        }
    }
}
