use std::collections::BTreeMap;

use attn_protocol::{
    Ask, DocBlockOpsMessage, DocBlockRefusedMessage, DocBlockSnapshotMessage, InitialStateMessage,
    MarkdownAnnotation, MarkdownAnnotationAnchor, MarkdownAnnotationsGetResultMessage,
    MarkdownAnnotationsSaveResultMessage, MarkdownAnnotationsSubmitResultMessage,
};
use attn_testkit::{Daemon, Request, Target, World, message};
use rune::Key;
use serde_json::{Value, json};

use super::tile::{desktop, profile, seed_tile};
use super::*;

const A1_DOC_JSON: &str = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"h2","c":["Migration Plan"]},
  {"id":"b_02","t":"p","c":["Move the cache to Postgres."]},
  {"id":"b_todo","t":"todo","attrs":{"checked":false},"c":["Verify replica lag"]}
]}
"#;

fn a1_seed(id: &str) -> Seed {
    with(seed(id, "Cache store migration"), |s| {
        s.body =
            "## Migration Plan\n\nMove the cache to Postgres.\n\n- [ ] Verify replica lag\n".into();
        s.body_doc_json = Some(A1_DOC_JSON.into());
    })
}

fn a1_settings() -> BTreeMap<String, String> {
    BTreeMap::from([("attn_docs_enabled".into(), "true".into())])
}

fn snapshot_reply(request: &Request, doc_id: &str, client_id: &str, doc_json: &str) -> Value {
    message(DocBlockSnapshotMessage {
        request_id: request["request_id"].as_str().map(str::to_owned),
        success: true,
        doc: Some(doc_id.into()),
        client: Some(client_id.into()),
        rev: Some(1),
        doc_json: Some(doc_json.into()),
        ..DocBlockSnapshotMessage::new()
    })
}

#[test]
fn seed_tile_edits_a1_plan_inline_and_preserves_seed_annotations() {
    let seed = a1_seed("s-a1");
    let existing_mark = MarkdownAnnotation {
        id: "ann-existing".into(),
        r#type: "comment".into(),
        text: Some("Check migration ordering".into()),
        anchor: Some(MarkdownAnnotationAnchor {
            block_id: "b_02".into(),
            exact: "Move the cache to Postgres.".into(),
            start: 0,
            end: 27,
            start_line: 3,
            end_line: 3,
            ..MarkdownAnnotationAnchor::default()
        }),
        created_at: 1_700_000_000_000,
        ..MarkdownAnnotation::default()
    };

    let daemon = Daemon::scripted().state(InitialStateMessage {
        profiles: Some(vec![profile()]),
        desktops: Some(vec![desktop(
            attn_testkit::tree::row(vec![attn_testkit::tree::pane("a"), seed_tile("s-a1")]),
            1,
        )]),
        settings: Some(a1_settings()),
        ..initial(vec![seed.clone()], vec![session("agent", "Agent a")])
    });
    let doc_seed = seed.clone();
    daemon.on("seed_document_get", move |req| {
        tile::document(req, doc_seed.clone(), Vec::new(), &[])
    });
    daemon.on("doc_block_open", |req| {
        snapshot_reply(req, "doc-seed-tile", "client-tile-1", A1_DOC_JSON)
    });
    let mark_for_get = existing_mark.clone();
    daemon.on("markdown_annotations_get", move |req| {
        message(MarkdownAnnotationsGetResultMessage {
            request_id: req["request_id"].as_str().unwrap().into(),
            success: true,
            document_uri: req["document_uri"].as_str().unwrap().into(),
            generation: 1,
            annotations: vec![mark_for_get.clone()],
            ..MarkdownAnnotationsGetResultMessage::new()
        })
    });
    daemon.on("markdown_annotations_save", |req| {
        let upserts: Vec<MarkdownAnnotation> = req
            .get("upserts")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let mut all = vec![MarkdownAnnotation {
            id: "ann-existing".into(),
            r#type: "comment".into(),
            text: Some("Check migration ordering".into()),
            anchor: Some(MarkdownAnnotationAnchor {
                block_id: "b_02".into(),
                exact: "Move the cache to Postgres.".into(),
                start: 0,
                end: 27,
                start_line: 3,
                end_line: 3,
                ..MarkdownAnnotationAnchor::default()
            }),
            created_at: 1_700_000_000_000,
            ..MarkdownAnnotation::default()
        }];
        for u in upserts {
            if !all.iter().any(|m| m.id == u.id) {
                all.push(u);
            }
        }
        message(MarkdownAnnotationsSaveResultMessage {
            request_id: req["request_id"].as_str().unwrap().into(),
            success: true,
            document_uri: req["document_uri"].as_str().unwrap().into(),
            generation: 2,
            annotations: all,
            ..MarkdownAnnotationsSaveResultMessage::new()
        })
    });
    daemon.on("markdown_annotations_submit", |req| {
        message(MarkdownAnnotationsSubmitResultMessage {
            request_id: req["request_id"].as_str().unwrap().into(),
            success: true,
            document_uri: req["document_uri"].as_str().unwrap().into(),
            generation: Some(3),
            annotations: Some(Vec::new()),
            ..MarkdownAnnotationsSubmitResultMessage::new()
        })
    });

    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    world.settle();

    let opened = world.daemon.sent_of("doc_block_open");
    assert!(
        opened.iter().any(|r| r["seed_id"] == "s-a1"),
        "expected doc_block_open for seed s-a1, got {opened:?}"
    );
    assert!(
        world
            .screen()
            .find(Target::key("seed-tile.t.plan.editor"))
            .is_some(),
        "A1 block editor should mount in Seed tile"
    );
    assert!(
        world
            .screen()
            .find(Target::key(
                "seed-tile.t.plan.editor.annotation.ann-existing"
            ))
            .is_some(),
        "existing Source::Seed annotation should remain visible"
    );

    // Edit block b_02 inline and verify doc_block_op is sent.
    world.gesture(|app| app.click(Target::key("seed-tile.t.plan.editor.block.b_02.input")));
    world.gesture(|app| app.type_text(" Safely."));
    let ops = world.daemon.sent_of("doc_block_op");
    assert!(
        !ops.is_empty(),
        "typing in Seed tile A1 editor should emit doc_block_op"
    );
    let first_op = ops.last().unwrap().clone();
    assert_eq!(first_op["doc"], "doc-seed-tile");
    assert_eq!(first_op["client"], "client-tile-1");
    assert!(
        first_op["ops_json"]
            .as_str()
            .unwrap_or_default()
            .contains("\"block_id\":\"b_02\""),
        "expected splice op targeting b_02, got {}",
        first_op["ops_json"]
    );
    world.daemon.emit(DocBlockOpsMessage {
        doc: "doc-seed-tile".into(),
        client: "client-tile-1".into(),
        rev: 2,
        op_id: first_op["op_id"].as_str().unwrap().into(),
        ops_json: first_op["ops_json"].as_str().unwrap().into(),
        ..DocBlockOpsMessage::new()
    });
    world.settle();

    // Pre-existing annotation survives inline A1 editing, and a new annotation saves + submits via Source::Seed.
    assert!(
        world
            .screen()
            .find(Target::key(
                "seed-tile.t.plan.editor.annotation.ann-existing"
            ))
            .is_some(),
        "existing annotation must survive inline A1 edit"
    );
    world.gesture(|app| app.click(Target::key("seed-tile.t.plan.editor.annotate")));
    world.gesture(|app| app.type_text("Looks good after edit"));
    world.gesture(|app| app.click(Target::key("seed-tile.t.plan.editor.annotate.save")));
    world.settle();

    let saved = world.daemon.sent_of("markdown_annotations_save");
    assert!(
        saved
            .iter()
            .any(|r| r["source_kind"] == "seed" && r["seed_id"] == "s-a1"),
        "expected markdown_annotations_save for Source::Seed(s-a1), got {saved:?}"
    );

    world.gesture(|app| app.click(Target::key("tile.t.document.send")));
    world.settle();
    let submitted = world.daemon.sent_of("markdown_annotations_submit");
    assert!(
        submitted
            .iter()
            .any(|r| r["source_kind"] == "seed" && r["seed_id"] == "s-a1"),
        "expected markdown_annotations_submit for Source::Seed(s-a1), got {submitted:?}"
    );

    world.advance(std::time::Duration::from_secs(5));
    assert!(
        world.runtime_is_at_rest(),
        "runtime not at rest: animating={} wake={:?}",
        world.runtime().animating,
        world.runtime().wake_deadline()
    );
}

#[test]
fn garden_drawer_edits_a1_plan_inline_and_stays_at_rest() {
    let seed = a1_seed("s-garden-a1");
    let d = Daemon::scripted().state(InitialStateMessage {
        settings: Some(a1_settings()),
        ..initial(vec![seed.clone()], Vec::new())
    });
    let doc_seed = seed.clone();
    d.on("seed_document_get", move |req| {
        tile::document(req, doc_seed.clone(), Vec::new(), &[])
    });
    d.on("doc_block_open", |req| {
        snapshot_reply(req, "doc-garden-1", "client-garden-1", A1_DOC_JSON)
    });

    let mut world = open_garden_sized(d, (1100.0, 800.0));
    open_row(&mut world, "Cache store migration");
    world.settle();

    assert!(
        world
            .screen()
            .find(Target::key("garden.plan.editor"))
            .is_some(),
        "A1 block editor should mount in Garden drawer"
    );
    assert!(
        world
            .daemon
            .sent_of("doc_block_open")
            .iter()
            .any(|r| r["seed_id"] == "s-garden-a1"),
        "Garden drawer should attach Block OT for s-garden-a1"
    );

    world.gesture(|app| app.click(Target::key("garden.plan.editor.block.b_02.input")));
    world.gesture(|app| app.type_text(" Fast."));
    let ops = world.daemon.sent_of("doc_block_op");
    assert!(
        !ops.is_empty(),
        "typing in Garden drawer A1 editor should emit doc_block_op"
    );
    let op = ops.last().unwrap().clone();
    assert_eq!(op["doc"], "doc-garden-1");
    world.daemon.emit(DocBlockOpsMessage {
        doc: "doc-garden-1".into(),
        client: "client-garden-1".into(),
        rev: 2,
        op_id: op["op_id"].as_str().unwrap().into(),
        ops_json: op["ops_json"].as_str().unwrap().into(),
        ..DocBlockOpsMessage::new()
    });
    world.settle();

    // Escape blurs out of the A1 input without closing the Garden drawer.
    key(&mut world, Key::Escape);
    assert!(
        world
            .screen()
            .find(Target::key("garden.plan.editor"))
            .is_some(),
        "Escape inside inline A1 editor should blur rather than close the Garden drawer"
    );
    // Remote Block OT op updates visible block text; resync triggers re-open snapshot.
    world.daemon.emit(DocBlockOpsMessage {
        doc: "doc-garden-1".into(),
        client: "client-garden-1".into(),
        rev: 3,
        op_id: "remote-cli-1".into(),
        ops_json: r#"[{"op":"splice","block_id":"b_02","at":0,"ins":"Remote: "}]"#.into(),
        ..DocBlockOpsMessage::new()
    });
    world.settle();
    let updated_val = world
        .screen()
        .get(Target::key("garden.plan.editor.block.b_02.input"))
        .value
        .unwrap_or_default();
    assert!(
        updated_val.starts_with("Remote: "),
        "remote doc_block_ops should update visible text, got {updated_val:?}"
    );
    let opens_before = world.daemon.sent_of("doc_block_open").len();
    world.daemon.emit(DocBlockRefusedMessage {
        doc: "doc-garden-1".into(),
        client: "client-garden-1".into(),
        error: "resync".into(),
        ..DocBlockRefusedMessage::new()
    });
    world.settle();
    assert!(
        world.daemon.sent_of("doc_block_open").len() > opens_before,
        "doc_block_refused(resync) should re-open Block OT snapshot"
    );

    // Pressing Escape again closes the Garden drawer and detaches its Block OT session.
    key(&mut world, Key::Escape);
    assert!(
        world
            .daemon
            .sent_of("doc_block_close")
            .iter()
            .any(|m| m["doc"] == "doc-garden-1" && m["client"] == "client-garden-1"),
        "closing Garden drawer should send doc_block_close"
    );
    world.advance(std::time::Duration::from_secs(5));
    assert!(
        world.runtime_is_at_rest(),
        "runtime not at rest: animating={} wake={:?}",
        world.runtime().animating,
        world.runtime().wake_deadline()
    );
}

#[test]
fn asks_side_panel_renders_a1_seed_read_only_with_interactive_checklists() {
    let seed = a1_seed("s-panel-a1");
    let ask = Ask {
        id: "a-panel-1".into(),
        session_id: "s1".into(),
        subject: "Review migration".into(),
        base_dir: "/tmp/s1".into(),
        created_at: "2026-11-13T09:00:00Z".into(),
        seed_id: Some("s-panel-a1".into()),
        seed_title: Some("Cache store migration".into()),
        seed_slug: Some("cache-migration".into()),
        ..Ask::default()
    };
    let mut settings = a1_settings();
    settings.insert("asks_enabled".into(), "true".into());
    settings.insert("asks_button_motion".into(), "off".into());

    let d = Daemon::scripted().state(InitialStateMessage {
        profiles: Some(vec![profile()]),
        desktops: Some(vec![desktop(attn_testkit::tree::pane("a"), 1)]),
        settings: Some(settings),
        asks: Some(vec![ask]),
        ..initial(vec![seed.clone()], vec![session("s1", "Agent 1")])
    });
    let doc_seed = seed.clone();
    d.on("seed_document_get", move |req| {
        tile::document(req, doc_seed.clone(), Vec::new(), &[])
    });
    d.on("doc_block_open", |req| {
        snapshot_reply(req, "doc-panel-1", "client-panel-1", A1_DOC_JSON)
    });

    let mut world = World::start_sized(d, (1280.0, 820.0));
    world.open_desktop();
    world.gesture(|app| app.key(crate::wire::sidebar::chord(attn_app::Action::DockAsks)));
    world.settle();

    world.gesture(|app| app.click(Target::key("asks.open-seed")));
    world.settle();

    assert!(
        world
            .screen()
            .find(Target::key("asks.panel.seed.plan.editor"))
            .is_some(),
        "Asks panel should mount A1 viewer"
    );
    assert!(
        world
            .screen()
            .find(Target::key("asks.panel.seed.plan.editor.page-width"))
            .is_none(),
        "Go::Panel must stay read-only without edit toolbar"
    );
    let b2_node = world
        .screen()
        .find(Target::key("asks.panel.seed.plan.editor.block.b_02.input"))
        .expect("Go::Panel should render block b_02 text");
    assert_ne!(
        b2_node.role, "text-field",
        "Go::Panel must render static read-only prose, not an editable text field"
    );
    assert_ne!(
        b2_node.role, "textbox",
        "Go::Panel must render static read-only prose, not a textbox"
    );
    assert_eq!(
        b2_node.name.as_deref(),
        Some("Move the cache to Postgres."),
        "Go::Panel should display block prose"
    );

    // Checklist remains interactive in Go::Panel and emits set_attr checked=true.
    world.gesture(|app| {
        app.click(Target::key(
            "asks.panel.seed.plan.editor.block.b_todo.check",
        ))
    });
    let ops = world.daemon.sent_of("doc_block_op");
    assert!(
        !ops.is_empty(),
        "toggling todo in Go::Panel should emit doc_block_op"
    );
    let op = ops.last().unwrap().clone();
    assert_eq!(op["doc"], "doc-panel-1");
    let ops_val: Value = serde_json::from_str(op["ops_json"].as_str().unwrap()).unwrap();
    assert_eq!(ops_val[0]["op"], json!("set_attr"));
    assert_eq!(ops_val[0]["block_id"], json!("b_todo"));
    assert_eq!(ops_val[0]["key"], json!("checked"));
    assert_eq!(ops_val[0]["value"], json!(true));

    world.daemon.emit(DocBlockOpsMessage {
        doc: "doc-panel-1".into(),
        client: "client-panel-1".into(),
        rev: 2,
        op_id: op["op_id"].as_str().unwrap().into(),
        ops_json: op["ops_json"].as_str().unwrap().into(),
        ..DocBlockOpsMessage::new()
    });
    world.settle();
    assert!(
        !world.runtime().animating,
        "Go::Panel must not repaint continuously while open"
    );
    assert!(
        world.runtime().wake_deadline().is_none_or(|d| d >= 3600.0),
        "Go::Panel should only have long-horizon ask age wake, got {:?}",
        world.runtime().wake_deadline()
    );

    // Closing the Asks sheet detaches the panel Block OT session and leaves zero animations.
    key(&mut world, Key::Escape);
    assert!(
        world
            .daemon
            .sent_of("doc_block_close")
            .iter()
            .any(|m| m["doc"] == "doc-panel-1" && m["client"] == "client-panel-1"),
        "closing Asks sheet should send doc_block_close for panel session"
    );
    assert!(!world.runtime().animating);
}

#[test]
fn flag_off_keeps_legacy_seed_on_markdown_reader() {
    let legacy = with(seed("s-legacy", "Legacy seed"), |s| {
        s.body = "Plain markdown plan.".into();
    });
    let doc_seed = legacy.clone();
    let mut world = tile::start("s-legacy", vec![legacy], move |req| {
        tile::document(req, doc_seed.clone(), Vec::new(), &[])
    });
    world.settle();

    assert!(
        world.daemon.sent_of("doc_block_open").is_empty(),
        "flag off + legacy seed must not open Block OT"
    );
    assert!(
        world
            .screen()
            .find(Target::key("seed-tile.t.plan.editor"))
            .is_none(),
        "flag off + legacy seed must stay on legacy markdown reader"
    );
    world.advance(std::time::Duration::from_secs(5));
    assert!(
        world.runtime_is_at_rest(),
        "runtime not at rest: animating={} wake={:?}",
        world.runtime().animating,
        world.runtime().wake_deadline()
    );
}

#[test]
fn flag_off_opens_existing_a1_seed_from_document_get_and_escape_does_not_climb_child_tile() {
    let parent = seed("s-parent", "Parent plot");
    let mut child = with(seed("s-child-a1", "Child A1 slice"), |s| {
        s.body = "## Plan\n\nDon't break -- keep it.\n".into();
        s.edges = vec![SeedEdge {
            kind: "part_of".into(),
            to: "s-parent".into(),
        }];
    });
    let child_doc_json = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"h2","c":["Plan"]},
  {"id":"b_02","t":"p","c":["Don't break -- keep it."]}
]}
"#;
    let mut full_child = child.clone();
    full_child.body_doc_json = Some(child_doc_json.into());
    // Seed list carries no body_doc_json (e.g. archived/unpushed seed); only seed_document_get returns it.
    child.body_doc_json = None;

    let daemon = Daemon::scripted().state(InitialStateMessage {
        profiles: Some(vec![profile()]),
        desktops: Some(vec![desktop(
            attn_testkit::tree::row(vec![attn_testkit::tree::pane("a"), seed_tile("s-child-a1")]),
            1,
        )]),
        settings: Some(BTreeMap::new()),
        ..initial(vec![parent], vec![session("agent", "Agent a")])
    });
    let doc_seed = full_child.clone();
    daemon.on("seed_document_get", move |req| {
        tile::document(req, doc_seed.clone(), Vec::new(), &[])
    });
    daemon.on("doc_block_open", move |req| {
        snapshot_reply(req, "doc-child-a1", "client-child-1", child_doc_json)
    });
    daemon.on("markdown_annotations_get", |req| {
        message(MarkdownAnnotationsGetResultMessage {
            request_id: req["request_id"].as_str().unwrap().into(),
            success: true,
            document_uri: req["document_uri"].as_str().unwrap().into(),
            generation: 1,
            annotations: Vec::new(),
            ..MarkdownAnnotationsGetResultMessage::new()
        })
    });
    daemon.on("markdown_annotations_save", |req| {
        let upserts: Vec<MarkdownAnnotation> = req
            .get("upserts")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        message(MarkdownAnnotationsSaveResultMessage {
            request_id: req["request_id"].as_str().unwrap().into(),
            success: true,
            document_uri: req["document_uri"].as_str().unwrap().into(),
            generation: 2,
            annotations: upserts,
            ..MarkdownAnnotationsSaveResultMessage::new()
        })
    });
    daemon.on("markdown_annotations_submit", |req| {
        message(MarkdownAnnotationsSubmitResultMessage {
            request_id: req["request_id"].as_str().unwrap().into(),
            success: true,
            document_uri: req["document_uri"].as_str().unwrap().into(),
            generation: Some(3),
            annotations: Some(Vec::new()),
            ..MarkdownAnnotationsSubmitResultMessage::new()
        })
    });

    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    world.settle();

    // Even with attn_docs_enabled=false, an existing A1 seed loaded via seed_document_get mounts the A1 editor.
    assert!(
        world
            .screen()
            .find(Target::key("seed-tile.t.plan.editor"))
            .is_some(),
        "existing A1 seed loaded via seed_document_get must mount A1 editor even when flag is off"
    );

    // Pressing Escape while editing a child seed block blurs without climbing to the parent plot.
    world.gesture(|app| app.click(Target::key("seed-tile.t.plan.editor.block.b_02.input")));
    key(&mut world, Key::Escape);
    assert!(
        world.daemon.sent_of("desktop_update_tile").is_empty(),
        "Escape inside child seed A1 editor must blur, not climb to parent plot"
    );

    // Annotating smart-punctuated text anchors cleanly (not orphaned), and Escape cancels composer without climbing.
    world.gesture(|app| app.click(Target::key("seed-tile.t.plan.editor.annotate")));
    key(&mut world, Key::Escape);
    assert!(
        world
            .screen()
            .find(Target::key("seed-tile.t.plan.editor.annotate.composer"))
            .is_none(),
        "Escape should cancel the seed annotation composer"
    );
    assert!(
        world.daemon.sent_of("desktop_update_tile").is_empty(),
        "Escape inside seed annotation composer must not climb to parent plot"
    );

    // Save and submit an annotation on smart-punctuated block b_02 and confirm orphaned_ids is empty.
    world.gesture(|app| app.click(Target::key("seed-tile.t.plan.editor.block.b_02.input")));
    world.gesture(|app| app.click(Target::key("seed-tile.t.plan.editor.annotate")));
    world.gesture(|app| app.type_text("Keep smart punctuation anchored"));
    world.gesture(|app| app.click(Target::key("seed-tile.t.plan.editor.annotate.save")));
    world.settle();
    world.gesture(|app| app.click(Target::key("tile.t.document.send")));
    world.settle();
    let submitted = world.daemon.sent_of("markdown_annotations_submit");
    assert!(!submitted.is_empty(), "expected annotation submit");
    let orphans = submitted
        .last()
        .unwrap()
        .get("orphaned_ids")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(
        orphans.is_empty(),
        "annotation on smart-punctuated A1 block must not be marked orphaned, got {orphans:?}"
    );
    world.advance(std::time::Duration::from_secs(5));
    assert!(world.runtime_is_at_rest());
}
