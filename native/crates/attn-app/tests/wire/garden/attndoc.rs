use std::collections::BTreeMap;

use attn_protocol::{
    Ask, DocBlockOpsMessage, DocBlockRefusedMessage, DocBlockSnapshotMessage, InitialStateMessage,
    MarkdownAnnotation, MarkdownAnnotationAnchor, MarkdownAnnotationsGetResultMessage,
    MarkdownAnnotationsSaveResultMessage, MarkdownAnnotationsSubmitResultMessage,
    ProfileArrangementChangedMessage, ProfileID,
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
    let mut settings = BTreeMap::new();
    settings.insert("attn_docs_enabled".into(), "true".into());
    settings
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
    let part = |part: &str| Target::key(format!("garden.plan.editor.{part}"));
    world.gesture(|app| app.click(part("block.b_01.handle")));
    assert!(
        world.screen().find(part("block-menu.move.down")).is_some(),
        "a block's handle opens its menu in the Garden drawer"
    );
    key(&mut world, Key::Escape);
    assert!(world.screen().find(part("block-menu.move.down")).is_none());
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
        session_id: attn_protocol::SessionID::new("s1"),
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

const B2: &str = "garden.plan.editor.block.b_02.input";

fn block_ot_ack(req: &Value, rev: i64) -> Value {
    json!({
        "event": "doc_block_ops",
        "doc": req["doc"],
        "client": req["client"],
        "rev": rev,
        "op_id": req["op_id"],
        "stamp": format!("s{rev}"),
        "ops_json": req["ops_json"],
        "sidecar_json": "{}"
    })
}

fn block_ot_refusal(req: &Value) -> Value {
    json!({
        "event": "doc_block_refused",
        "doc": req["doc"],
        "client": req["client"],
        "op_id": req["op_id"],
        "error": "resync"
    })
}

fn seed_ot_daemon(
    client: &'static str,
    on_open: impl Fn(usize) -> (i64, String) + Send + 'static,
    on_op: impl Fn(&Value) -> Option<Value> + Send + 'static,
) -> Daemon {
    seed_ot_daemon_with_applied(
        client,
        move |opens, _| {
            let (rev, doc_json) = on_open(opens);
            (rev, doc_json, Some(false))
        },
        on_op,
    )
}

fn seed_ot_daemon_with_applied(
    client: &'static str,
    on_open: impl Fn(usize, Option<&str>) -> (i64, String, Option<bool>) + Send + 'static,
    on_op: impl Fn(&Value) -> Option<Value> + Send + 'static,
) -> Daemon {
    let seed = a1_seed("s-garden-a1");
    let d = Daemon::scripted().state(InitialStateMessage {
        settings: Some(a1_settings()),
        ..initial(vec![seed.clone()], Vec::new())
    });
    d.on("seed_document_get", move |req| {
        tile::document(req, seed.clone(), Vec::new(), &[])
    });
    let opens = std::sync::atomic::AtomicUsize::new(0);
    d.on("doc_block_open", move |req| {
        let pending_op_id = req.get("pending_op_id").and_then(Value::as_str);
        let (rev, doc_json, pending_op_applied) = on_open(
            opens.fetch_add(1, std::sync::atomic::Ordering::SeqCst),
            pending_op_id,
        );
        let mut snap = json!({
            "event": "doc_block_snapshot",
            "request_id": req["request_id"],
            "success": true,
            "doc": "bd-seed",
            "client": client,
            "rev": rev,
            "stamp": format!("s{rev}"),
            "doc_json": doc_json,
            "sidecar_json": "{}"
        });
        if pending_op_id.is_some()
            && let Some(applied) = pending_op_applied
        {
            snap["pending_op_applied"] = json!(applied);
        }
        snap
    });
    d.on("doc_block_op", on_op);
    d
}

fn drawer_world(daemon: Daemon) -> World {
    let mut world = open_garden_sized(daemon, (1100.0, 800.0));
    open_row(&mut world, "Cache store migration");
    world.settle();
    world
}

fn type_into_b2(world: &mut World, text: &str) {
    world.gesture(|app| {
        app.click(Target::key(B2));
        app.type_text(text);
    });
    world.settle();
}

fn type_at_end_of_b2(world: &mut World, text: &str) {
    world.gesture(|app| app.click(Target::key(B2)));
    key(world, Key::End);
    world.gesture(|app| app.type_text(text));
    world.settle();
}

fn b2_value(world: &World) -> String {
    world
        .screen()
        .get(Target::key(B2))
        .value
        .unwrap_or_default()
}

fn spliced_text(req: &Value) -> String {
    let ops: Value = serde_json::from_str(req["ops_json"].as_str().unwrap()).unwrap();
    ops.as_array()
        .unwrap()
        .iter()
        .filter(|op| op["op"] == "splice")
        .map(|op| op["ins"].as_str().unwrap().to_owned())
        .collect()
}

#[derive(Default)]
struct OpLog {
    rev: i64,
    replies: BTreeMap<String, (i64, String)>,
    applied: Vec<String>,
    stale_next: bool,
}

fn dedup_daemon(client: &'static str, log: std::sync::Arc<std::sync::Mutex<OpLog>>) -> Daemon {
    let open_log = log.clone();
    seed_ot_daemon(
        client,
        move |_| (open_log.lock().unwrap().rev, A1_DOC_JSON.to_owned()),
        move |req| {
            let mut log = log.lock().unwrap();
            let op_id = req["op_id"].as_str().unwrap_or_default().to_owned();
            let (rev, ops) = if log.stale_next {
                log.stale_next = false;
                (1, "[]".to_owned())
            } else if let Some((rev, ops)) = log.replies.get(&op_id) {
                (*rev, ops.clone())
            } else {
                log.rev += 1;
                let ops = req["ops_json"].as_str().unwrap_or_default().to_owned();
                let rev = log.rev;
                log.replies.insert(op_id.clone(), (rev, ops.clone()));
                log.applied.push(ops.clone());
                (rev, ops)
            };
            Some(json!({
                "event": "doc_block_ops",
                "doc": req["doc"],
                "client": req["client"],
                "rev": rev,
                "op_id": op_id,
                "stamp": format!("s{rev}"),
                "ops_json": ops,
                "sidecar_json": "{}"
            }))
        },
    )
}

#[test]
fn a_seed_edit_after_an_app_restart_reaches_the_daemon_despite_the_ops_an_earlier_run_sent() {
    let log = std::sync::Arc::new(std::sync::Mutex::new(OpLog {
        rev: 1,
        ..OpLog::default()
    }));
    {
        let mut first = drawer_world(dedup_daemon("c-first", log.clone()));
        type_into_b2(&mut first, " one");
    }
    let applied_before = log.lock().unwrap().applied.len();
    assert!(
        applied_before > 0,
        "the first run's edit must reach the daemon"
    );

    let mut second = drawer_world(dedup_daemon("c-second", log.clone()));
    type_into_b2(&mut second, " two");
    type_into_b2(&mut second, " more");
    let applied = log.lock().unwrap().applied.clone();
    assert!(
        applied.len() >= applied_before + 2,
        "both gestures of the second run must reach the daemon, got {applied:?}"
    );
}

#[test]
fn a_seed_reply_with_no_newer_rev_for_the_op_in_flight_does_not_stop_later_ops() {
    let log = std::sync::Arc::new(std::sync::Mutex::new(OpLog {
        rev: 1,
        stale_next: true,
        ..OpLog::default()
    }));
    let mut world = drawer_world(dedup_daemon("c-app", log.clone()));
    type_into_b2(&mut world, " first");
    type_into_b2(&mut world, " second");
    assert!(
        world.daemon.sent_of("doc_block_op").len() >= 2,
        "an op after a stale-rev ack must still be sent"
    );
    assert!(
        !log.lock().unwrap().applied.is_empty(),
        "the later op must reach the daemon"
    );
}

#[test]
fn a_refused_seed_op_keeps_the_typed_text_and_sends_it_again_on_the_new_snapshot() {
    let ops_seen = std::sync::atomic::AtomicUsize::new(0);
    let d = seed_ot_daemon(
        "c-app",
        |_| (1, A1_DOC_JSON.to_owned()),
        move |req| {
            if ops_seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                Some(block_ot_refusal(req))
            } else {
                Some(block_ot_ack(req, 2))
            }
        },
    );
    let mut world = drawer_world(d);

    type_into_b2(&mut world, " world");

    assert!(b2_value(&world).contains(" world"));
    let sent = world.daemon.sent_of("doc_block_op");
    assert!(sent.len() >= 2, "refused op must be resent: {sent:?}");
    assert_eq!(
        sent[1]["op_id"], sent[0]["op_id"],
        "retry after refusal must keep the stable op_id"
    );
    assert_eq!(sent[1]["base_rev"], 1);
    let resent_text: String = sent[1..].iter().map(spliced_text).collect();
    assert_eq!(resent_text, " world");
}

#[test]
fn a_resync_from_the_daemon_keeps_typing_it_has_not_acknowledged() {
    let ops_seen = std::sync::atomic::AtomicUsize::new(0);
    let d = seed_ot_daemon(
        "c-app",
        |_| (1, A1_DOC_JSON.to_owned()),
        move |req| {
            let idx = ops_seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if idx == 0 {
                None
            } else {
                Some(block_ot_ack(req, 1 + idx as i64))
            }
        },
    );
    let mut world = drawer_world(d);

    type_into_b2(&mut world, " Fast.");
    world.daemon.emit(DocBlockRefusedMessage {
        doc: "bd-seed".into(),
        client: "c-app".into(),
        error: "resync".into(),
        ..DocBlockRefusedMessage::new()
    });
    world.settle();

    assert!(b2_value(&world).contains(" Fast."));
    let sent = world.daemon.sent_of("doc_block_op");
    assert!(sent.len() >= 2, "the unacknowledged text is sent again");
    assert_eq!(
        sent[1]["op_id"], sent[0]["op_id"],
        "unacknowledged in-flight op is replayed with its stable op_id"
    );
    let resent_text: String = sent[1..].iter().map(spliced_text).collect();
    assert_eq!(resent_text, " Fast.");
}

#[test]
fn seed_text_typed_while_the_daemon_is_away_survives_the_reconnect_and_reaches_the_daemon() {
    let d = seed_ot_daemon(
        "c-app",
        |opens| {
            if opens == 0 {
                (1, A1_DOC_JSON.to_owned())
            } else {
                (2, A1_DOC_JSON.replace("Postgres.", "Postgres.!"))
            }
        },
        |req| Some(block_ot_ack(req, 2)),
    );
    let mut world = drawer_world(d);

    type_at_end_of_b2(&mut world, "!");
    world.daemon.refuse_connections(true);
    world.daemon.disconnect();
    world.settle();
    type_at_end_of_b2(&mut world, " offline");
    let before = world.daemon.connections();
    world.daemon.refuse_connections(false);
    world.wait_for_reconnect(before);
    world.settle();

    assert!(b2_value(&world).contains(" offline"));
    let sent = world.daemon.sent_of("doc_block_op");
    let resent = sent.last().expect("the offline text goes to the daemon");
    assert_eq!(resent["base_rev"], 2);
    assert_eq!(spliced_text(resent), " offline");
}

#[test]
fn a_seed_reconnect_after_the_daemon_kept_the_unacknowledged_op_does_not_type_it_twice() {
    let d = seed_ot_daemon_with_applied(
        "c-app",
        |opens, _| {
            if opens == 0 {
                (1, A1_DOC_JSON.to_owned(), Some(false))
            } else {
                (
                    2,
                    A1_DOC_JSON.replace(
                        "Move the cache to Postgres.",
                        "Move the cache to Postgres.!",
                    ),
                    Some(true),
                )
            }
        },
        |_| None,
    );
    let mut world = drawer_world(d);

    type_at_end_of_b2(&mut world, "!");
    world.reconnect();
    world.settle();

    assert_eq!(b2_value(&world), "Move the cache to Postgres.!");
    let sent_ops = world.daemon.sent_of("doc_block_op");
    assert_eq!(sent_ops.len(), 1);
    let opens = world.daemon.sent_of("doc_block_open");
    assert_eq!(opens[1]["pending_op_id"], sent_ops[0]["op_id"]);
}

#[test]
fn a_seed_batch_the_daemon_refuses_twice_halts_without_evicting_typed_text() {
    let d = seed_ot_daemon(
        "c-app",
        |_| (1, A1_DOC_JSON.to_owned()),
        |req| Some(block_ot_refusal(req)),
    );
    let mut world = drawer_world(d);

    type_into_b2(&mut world, "!");

    assert_eq!(world.daemon.sent_of("doc_block_op").len(), 2);
    assert!(b2_value(&world).contains('!'));
    let notice = world
        .screen()
        .get(Target::key("garden.plan.editor.save-error"));
    assert!(
        notice.name.as_deref().unwrap_or("").contains("resync"),
        "halted seed refusal must surface an error notice: {notice:?}"
    );
    world.advance(std::time::Duration::from_secs(5));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_seed_reconnect_after_the_daemon_kept_the_in_flight_op_still_sends_the_text_queued_behind_it() {
    let d = seed_ot_daemon_with_applied(
        "c-app",
        |opens, _| {
            if opens == 0 {
                (1, A1_DOC_JSON.to_owned(), Some(false))
            } else {
                (
                    2,
                    A1_DOC_JSON.replace("Postgres.", "Postgres.a"),
                    Some(true),
                )
            }
        },
        |_| None,
    );
    let mut world = drawer_world(d);

    type_at_end_of_b2(&mut world, "abc");
    world.reconnect();
    world.settle();

    assert_eq!(b2_value(&world), "Move the cache to Postgres.abc");
    let sent = world.daemon.sent_of("doc_block_op");
    let opens = world.daemon.sent_of("doc_block_open");
    assert_eq!(opens[1]["pending_op_id"], sent[0]["op_id"]);
    let resent = sent.last().expect("the queued text goes to the daemon");
    assert_eq!(resent["base_rev"], 2);
    assert_eq!(spliced_text(resent), "bc");
}

#[test]
fn a_seed_edit_typed_before_initial_attach_does_not_send_since_rev_zero() {
    let seed = a1_seed("s-garden-a1");
    let d = Daemon::scripted().state(InitialStateMessage {
        settings: Some(a1_settings()),
        ..initial(vec![seed.clone()], Vec::new())
    });
    d.on("seed_document_get", move |req| {
        tile::document(req, seed.clone(), Vec::new(), &[])
    });
    let opens = std::sync::atomic::AtomicUsize::new(0);
    d.on("doc_block_open", move |req| {
        let idx = opens.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if idx == 0 {
            return json!({
                "event": "doc_block_snapshot",
                "request_id": req["request_id"],
                "success": false,
                "error": "temporarily unavailable"
            });
        }
        let mut snap = json!({
            "event": "doc_block_snapshot",
            "request_id": req["request_id"],
            "success": true,
            "doc": "bd-seed",
            "client": "c-app",
            "rev": 1,
            "stamp": "s1",
            "doc_json": A1_DOC_JSON,
            "sidecar_json": "{}"
        });
        if req.get("since_rev") == Some(&json!(0)) {
            snap["since_ops"] = json!([{
                "rev": 1,
                "op_id": "hist-1",
                "ops_json": "[{\"op\":\"splice\",\"block_id\":\"b_02\",\"at\":0,\"del\":0,\"ins\":\"Move \"}]"
            }]);
        }
        snap
    });
    d.on("doc_block_op", |req| Some(block_ot_ack(req, 2)));

    let mut world = drawer_world(d);
    type_at_end_of_b2(&mut world, "!");
    world.reconnect();
    world.settle();

    let opens = world.daemon.sent_of("doc_block_open");
    assert!(
        opens.iter().all(|req| req.get("since_rev").is_none()),
        "pre-attach opens must never send since_rev: {opens:?}"
    );
    assert_eq!(b2_value(&world), "Move the cache to Postgres.!");
    let sent = world.daemon.sent_of("doc_block_op");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["base_rev"], 1);
    assert_eq!(spliced_text(&sent[0]), "!");
}

#[test]
fn a_seed_resync_rebases_typed_text_onto_a_block_the_snapshot_changed() {
    let ops_seen = std::sync::atomic::AtomicUsize::new(0);
    let d = seed_ot_daemon(
        "c-app",
        |opens| {
            if opens == 0 {
                (1, A1_DOC_JSON.to_owned())
            } else {
                (
                    2,
                    A1_DOC_JSON.replace("Migration Plan", "Migration Plan v2"),
                )
            }
        },
        move |req| {
            let n = ops_seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if n == 0 {
                Some(block_ot_refusal(req))
            } else {
                Some(block_ot_ack(req, 2 + n as i64))
            }
        },
    );
    let mut world = drawer_world(d);
    let heading = "garden.plan.editor.block.b_01.input";

    let [hx, hy, _, hh] = world
        .screen()
        .bounds(Target::key(heading))
        .expect("heading block input");
    world.gesture(|app| {
        app.click_at((hx + 12.0, hy + hh * 0.5));
        app.key(Key::End.into());
        app.type_text("!");
        app.click(Target::key(B2));
        app.key(Key::End.into());
        app.type_text("!");
    });
    world.settle();

    assert_eq!(
        world
            .screen()
            .get(Target::key(heading))
            .value
            .unwrap_or_default(),
        "Migration Plan v2!"
    );
    assert_eq!(b2_value(&world), "Move the cache to Postgres.!");
}

#[test]
fn seed_tile_a1_plan_and_annotations_are_horizontally_centered_in_normal_mode() {
    let seed = a1_seed("s-center");
    let daemon = Daemon::scripted().state(InitialStateMessage {
        profiles: Some(vec![profile()]),
        desktops: Some(vec![desktop(seed_tile("s-center"), 1)]),
        settings: Some(a1_settings()),
        ..initial(vec![seed.clone()], vec![])
    });
    let doc_seed = seed.clone();
    daemon.on("seed_document_get", move |req| {
        tile::document(req, doc_seed.clone(), Vec::new(), &[])
    });
    daemon.on("doc_block_open", |req| {
        snapshot_reply(req, "doc-seed-center", "client-center", A1_DOC_JSON)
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

    let mut world = World::start_sized(daemon, (1400.0, 900.0));
    world.open_desktop();
    world.settle();

    let plan = world
        .screen()
        .bounds(Target::key("seed-tile.t.plan"))
        .expect("seed plan container");
    let editor = world
        .screen()
        .bounds(Target::key("seed-tile.t.plan.editor"))
        .expect("seed a1 plan editor");
    let annotations = world
        .screen()
        .bounds(Target::key("seed-tile.t.plan.editor.annotations"))
        .expect("seed annotations bar");

    let left = editor[0] - plan[0];
    let right = (plan[0] + plan[2]) - (editor[0] + editor[2]);
    assert!(
        editor[2] <= 641.0,
        "seed normal mode should stay at reading measure, got width {}",
        editor[2]
    );
    assert!(
        left > 100.0 && (left - right).abs() <= 2.0,
        "seed a1 plan must be horizontally centered: left={left}, right={right}, editor={editor:?}, plan={plan:?}"
    );
    assert!(
        (annotations[0] - editor[0]).abs() <= 2.0,
        "seed annotations bar should align with centered plan: annotations={annotations:?}, editor={editor:?}"
    );
    assert!(world.runtime_is_at_rest());
}

const TABLE_DOC_JSON: &str = r#"{"v":1,"blocks":[
  {"id":"b_01","t":"h2","c":["Migration Plan"]},
  {"id":"b_02","t":"p","c":["Move the cache to Postgres."]},
  {"id":"b_tab","t":"table","cols":[{"id":"c1","w":1},{"id":"c2","w":1}],"kids":[
    {"id":"b_r1","t":"tr","kids":[{"id":"b_c1","t":"td","c":["Store"]},{"id":"b_c2","t":"td","c":["Owner"]}]},
    {"id":"b_r2","t":"tr","kids":[{"id":"b_c3","t":"td","c":["Cache"]},{"id":"b_c4","t":"td","c":["Nobody"]}]}
  ]}
]}
"#;

fn typed_to_agent(world: &World) -> String {
    world
        .daemon
        .sent_of("pty_input")
        .iter()
        .map(|r| r["data"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn block_look(world: &World, block: &str) -> Vec<(Option<rune::Color>, rune::Color)> {
    let field = format!("seed-tile.t.plan.editor.block.{block}.input");
    let elements = world.runtime().elements();
    let at = elements
        .iter()
        .position(|e| e.key.as_deref() == Some(field.as_str()))
        .unwrap_or_else(|| panic!("no {field}"));
    std::iter::successors(Some(at), |&i| elements[i].parent)
        .map(|i| &elements[i])
        .take_while(|e| e.key.as_deref() != Some("seed-tile.t.plan.editor"))
        .map(|e| (e.border_color, e.fill))
        .collect()
}

fn holds_keyboard(world: &World) -> Option<String> {
    world.screen().focused().and_then(|n| n.key)
}

#[test]
fn a_seed_tile_gives_the_keyboard_back_to_the_agent_from_a_block_or_a_comment_and_keeps_the_text() {
    let mut seed = a1_seed("s-a1");
    seed.body_doc_json = Some(TABLE_DOC_JSON.into());
    let shown = desktop(
        attn_testkit::tree::row(vec![attn_testkit::tree::pane("a"), seed_tile("s-a1")]),
        1,
    );
    let daemon = Daemon::scripted().state(InitialStateMessage {
        profiles: Some(vec![profile()]),
        desktops: Some(vec![shown.clone()]),
        settings: Some(a1_settings()),
        ..initial(vec![seed.clone()], vec![session("agent", "Agent a")])
    });
    daemon.on("seed_document_get", move |req| {
        tile::document(req, seed.clone(), Vec::new(), &[])
    });
    daemon.on("doc_block_open", |req| {
        snapshot_reply(req, "doc", "client", TABLE_DOC_JSON)
    });
    super::super::keys::activates_shown_tiles(&daemon, profile(), shown);
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    world.settle();

    let go_back = |world: &mut World, by_keys: bool| {
        if by_keys {
            super::super::keys::press(world, &attn_app::Action::TerminalFocusLeft);
        } else {
            world.gesture(|app| app.click(Target::role("group").name("Agent a")));
        }
    };
    let agent = holds_keyboard(&world);
    let blocks = ["b_c4", "b_02"];
    let at_rest = blocks.map(|b| block_look(&world, b));
    let mut expected = String::new();
    for by_keys in [false, true] {
        for (field, open) in [
            ("block.b_c4.input", "block.b_c4.input"),
            ("block.b_02.input", "block.b_02.input"),
            ("annotate.input", "annotate"),
        ] {
            let field = format!("seed-tile.t.plan.editor.{field}");
            let open = Target::key(format!("seed-tile.t.plan.editor.{open}"));
            world.gesture(|app| app.click(open));
            world.gesture(|app| app.type_text("kept"));
            assert_eq!(holds_keyboard(&world).as_deref(), Some(field.as_str()));
            let written = world.screen().get(Target::key(field.clone())).value;
            assert!(
                written.as_deref().is_some_and(|v| v.contains("kept")),
                "{field} takes what is typed: {written:?}"
            );

            for (block, at_rest) in blocks.iter().zip(&at_rest) {
                assert_eq!(
                    block_look(&world, block) != *at_rest,
                    field.contains(block),
                    "{block} is highlighted only while it has the keyboard: {field}"
                );
            }

            go_back(&mut world, by_keys);
            assert_eq!(
                blocks.map(|b| block_look(&world, b)),
                at_rest,
                "{field}, by keys {by_keys}"
            );
            world.gesture(|app| app.type_text("hi "));
            expected.push_str("hi ");
            assert_eq!(
                typed_to_agent(&world),
                expected,
                "{field}, by keys {by_keys}"
            );
            assert_eq!(holds_keyboard(&world), agent, "{field}, by keys {by_keys}");
            assert_eq!(
                world.screen().get(Target::key(field.clone())).value,
                written,
                "{field} keeps its text"
            );
        }
        world.gesture(|app| app.click(Target::key("seed-tile.t.plan.editor.annotate.cancel")));
        go_back(&mut world, by_keys);
    }
    world.advance(std::time::Duration::from_secs(5));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_seed_tile_sends_the_plan_changes_still_unsent_at_a_profile_switch() {
    let seed = a1_seed("s-a1");
    let daemon = Daemon::scripted().state(InitialStateMessage {
        profiles: Some(vec![profile()]),
        desktops: Some(vec![desktop(
            attn_testkit::tree::row(vec![attn_testkit::tree::pane("a"), seed_tile("s-a1")]),
            1,
        )]),
        settings: Some(a1_settings()),
        ..initial(vec![seed.clone()], vec![session("agent", "Agent a")])
    });
    daemon.on("seed_document_get", move |req| {
        tile::document(req, seed.clone(), Vec::new(), &[])
    });
    daemon.on("doc_block_open", |req| {
        snapshot_reply(req, "doc-seed-tile", "client-tile-1", A1_DOC_JSON)
    });
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    world.settle();
    world.gesture(|app| {
        app.click(Target::key("seed-tile.t.plan.editor.block.b_02.input"));
        app.type_text("!");
    });
    world.gesture(|app| app.type_text(" more"));
    let in_flight = world.daemon.sent_of("doc_block_op");
    assert_eq!(
        in_flight.len(),
        1,
        "one change is on its way: {in_flight:?}"
    );

    let mut side = desktop(
        attn_testkit::tree::row(vec![attn_testkit::tree::pane("a")]),
        1,
    );
    side.id = "side/desktop_1".into();
    side.profile_id = ProfileID::new("side");
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("side"),
            name: "Side".into(),
            current_desktop_id: "side/desktop_1".into(),
            ..Profile::default()
        },
        desktops: vec![side],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    let acknowledge = |world: &mut World, op: &Value, rev: i64| {
        world.daemon.emit(DocBlockOpsMessage {
            doc: "doc-seed-tile".into(),
            client: "client-tile-1".into(),
            rev,
            op_id: op["op_id"].as_str().unwrap().into(),
            ops_json: op["ops_json"].as_str().unwrap().into(),
            ..DocBlockOpsMessage::new()
        });
        world.settle();
    };
    acknowledge(&mut world, &in_flight[0], 2);

    let sent = world.daemon.sent_of("doc_block_op");
    let ops: Vec<Value> = serde_json::from_str(sent[1]["ops_json"].as_str().unwrap()).unwrap();
    let rest: String = ops.iter().map(|op| op["ins"].as_str().unwrap()).collect();
    assert_eq!(rest, " more");
    assert!(world.daemon.sent_of("doc_block_close").is_empty());

    acknowledge(&mut world, &sent[1], 3);
    assert_eq!(world.daemon.sent_of("doc_block_close").len(), 1);
}
