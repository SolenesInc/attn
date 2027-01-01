use crate::wire::mac;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_protocol::{
    Desktop, DesktopPane, DesktopTileContentMessage, InitialStateMessage, Profile,
    ProfileArrangementChangedMessage, ProfileID, Session,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World};
use serde_json::{Value, json};

const DESKTOP: &str = "work/desktop_1";
const PLAN: &str = "/work/a/plan.md";
const DOC: &str = "# Plan\n\nCache the tile layout before the first paint.\n";

/// The draft the daemon keeps for the document, and how it answers.
#[derive(Default)]
struct Kept {
    marks: Vec<Value>,
    generation: i64,
    /// Reads, or saves, to refuse before answering.
    refuse_reads: usize,
    refuse_saves: usize,
    /// What a send answers: its status and error.
    submit: Option<(&'static str, Option<&'static str>)>,
    /// The session the tile is bound to, when not the first agent's.
    bound: Option<&'static str>,
    /// The tile shows in its own window.
    popped: bool,
    /// The tile shows seed `s-plan` instead of the file, tended by the session named, if any.
    seed: Option<Option<&'static str>>,
    /// The smallest window attn supports, 800 by 600 at 150% text.
    smallest: bool,
    /// The blocks of the seed's body, when attn docs draws it.
    blocks: Option<&'static str>,
}

type Shared = Arc<Mutex<Kept>>;

/// A session whose name is longer than any header has room for.
const LONG_NAMED: &str = "s-long";
const LONG_NAME: &str =
    "reading-surfaces-annotations-and-review-file-layout-at-the-smallest-supported-size";

fn start() -> (World, Shared) {
    start_with(DOC, Kept::default())
}

fn start_with(doc: &str, kept: Kept) -> (World, Shared) {
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        }]),
        sessions: Some(
            [
                ("s-a", "Agent a", "idle"),
                ("s-b", "Agent b", "pending_approval"),
            ]
            .into_iter()
            .chain(
                (kept.bound == Some(LONG_NAMED)).then_some((LONG_NAMED, LONG_NAME, "idle")),
            )
            .map(|(id, label, state)| Session {
                id: attn_protocol::SessionID::new(id),
                label: label.into(),
                state: attn_protocol::SessionState::from_wire(state),
                directory: "/work/a".into(),
                profile_id: ProfileID::new("work"),
                ..Session::default()
            })
            .collect(),
        ),
        desktops: Some(vec![desktop(
            row([pane("a"), pane("b")]
                .into_iter()
                .filter(|_| !kept.smallest)
                .chain([match kept.seed {
                    Some(_) => json!({
                        "type": "tile",
                        "tile_id": "m",
                        "tile_kind": "seed",
                        "tile_params": "s-plan",
                    }),
                    None => json!({
                        "type": "tile",
                        "tile_id": "m",
                        "tile_kind": "markdown",
                        "tile_params": json!({ "path": PLAN }).to_string(),
                        "tile_session_id": kept.bound.unwrap_or("s-a"),
                        "window": kept.popped.then(|| json!({"x": 60.0, "y": 60.0, "width": 900.0, "height": 700.0})),
                    }),
                }])
                .collect::<Vec<_>>()),
            1,
        )]),
        seeds: kept.seed.map(|tender| vec![with_blocks(plan_seed(doc, tender), kept.blocks)]),
        settings: Some({
            let mut settings = std::collections::BTreeMap::new();
            settings.extend(
                kept.smallest
                    .then(|| ("uiScale".to_owned(), "1.5".to_owned())),
            );
            settings.extend(
                (kept.blocks.is_some()).then(|| ("attn_docs_enabled".to_owned(), "true".to_owned())),
            );
            settings
        }),
        ..InitialStateMessage::new()
    });
    if kept.seed.is_some() {
        let (doc, tender, blocks) = (doc.to_owned(), kept.seed.flatten(), kept.blocks);
        if let Some(blocks) = blocks {
            daemon.on("doc_block_open", move |r| {
                json!({
                    "event": "doc_block_snapshot",
                    "request_id": r["request_id"],
                    "success": true,
                    "doc": "doc-plan",
                    "client": "client-1",
                    "rev": 1,
                    "doc_json": blocks,
                })
            });
        }
        daemon.on("seed_document_get", move |r| {
            json!({
                "event": "seed_document_get_result",
                "request_id": r["request_id"],
                "success": true,
                "document": { "seed": with_blocks(plan_seed(&doc, tender), blocks), "notes": [], "notes_total": 0, "children": [] },
            })
        });
    }
    let kept = Arc::new(Mutex::new(kept));
    let draft = |kept: &Kept, r: &Value, event: &str, success: bool| {
        json!({
            "event": event,
            "request_id": r["request_id"],
            "document_uri": r["document_uri"],
            "source_kind": r["source_kind"],
            "success": success,
            "error": (!success).then_some("the store is busy"),
            "annotations": kept.marks,
            "generation": kept.generation,
        })
    };
    let read = kept.clone();
    daemon.on("markdown_annotations_get", move |r| {
        let mut kept = read.lock().unwrap();
        let refused = kept.refuse_reads > 0;
        kept.refuse_reads = kept.refuse_reads.saturating_sub(1);
        draft(&kept, r, "markdown_annotations_get_result", !refused)
    });
    let written = kept.clone();
    daemon.on("markdown_annotations_save", move |r| {
        let mut kept = written.lock().unwrap();
        if kept.refuse_saves > 0 {
            kept.refuse_saves -= 1;
            return draft(&kept, r, "markdown_annotations_save_result", false);
        }
        let removed: Vec<&str> = r["removed_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        kept.marks
            .retain(|m| !removed.contains(&m["id"].as_str().unwrap_or_default()));
        for upsert in r["upserts"].as_array().into_iter().flatten() {
            kept.marks.retain(|m| m["id"] != upsert["id"]);
            kept.marks.push(upsert.clone());
        }
        kept.generation += 1;
        draft(&kept, r, "markdown_annotations_save_result", true)
    });
    let sending = kept.clone();
    daemon.on("markdown_annotations_submit", move |r| {
        let mut kept = sending.lock().unwrap();
        let (status, error) = match r["target_seed_id"].as_str() {
            Some(_) => ("noted", None),
            None => kept.submit.unwrap_or(("delivered", None)),
        };
        let went = matches!(status, "delivered" | "noted");
        if went {
            kept.marks.clear();
            kept.generation += 1;
        }
        let mut reply = draft(
            &kept,
            r,
            "markdown_annotations_submit_result",
            went || status == "skipped_pending_approval",
        );
        reply["status"] = json!(status);
        reply["error"] = json!(error);
        reply["target_session_id"] = r["target_session_id"].clone();
        if !went {
            reply.as_object_mut().unwrap().remove("generation");
            reply.as_object_mut().unwrap().remove("annotations");
        }
        reply
    });
    daemon.on("desktop_update_tile", |r| {
        json!({ "event": "desktop_update_tile_result", "request_id": r["request_id"], "success": r["tile_session_id"] != "s-refused" })
    });
    let seed = kept.lock().unwrap().seed.is_some();
    let size = match *kept.lock().unwrap() {
        Kept { smallest: true, .. } => (800.0, 600.0),
        _ => (2600.0, 900.0),
    };
    let mut world = World::start_sized(daemon, size);
    world.open_desktop();
    if !seed {
        world.daemon.emit(content(doc));
    }
    world.settle();
    (world, kept)
}

/// Seed `s-plan`, whose body is `body`, tended by session `tender` when there is one.
fn plan_seed(body: &str, tender: Option<&str>) -> attn_protocol::Seed {
    attn_protocol::Seed {
        profile_id: ProfileID::new("work"),
        id: "s-plan".into(),
        title: "Plan".into(),
        body: body.into(),
        status: "planted".into(),
        claimed: tender.is_some(),
        tender: tender.map(|session| attn_protocol::PartyView {
            name: "Agent b".into(),
            session_id: Some(attn_protocol::SessionID::new(session)),
            ..attn_protocol::PartyView::default()
        }),
        rev: 1,
        ..attn_protocol::Seed::default()
    }
}

fn with_blocks(seed: attn_protocol::Seed, blocks: Option<&str>) -> attn_protocol::Seed {
    attn_protocol::Seed {
        body_doc_json: blocks.map(str::to_owned),
        ..seed
    }
}

fn desktop(tree: Value, revision: i64) -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: ProfileID::new("work"),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: tree.to_string(),
        active_pane_id: "a".into(),
        panes: ["a", "b"]
            .map(|p| DesktopPane {
                desktop_id: DESKTOP.into(),
                pane_id: p.into(),
                runtime_id: attn_protocol::TerminalID::new(format!("r-{p}")),
                session_id: attn_protocol::SessionID::new(format!("s-{p}")),
                kind: attn_protocol::LayoutPaneKind::Agent,
                ..DesktopPane::default()
            })
            .to_vec(),
        revision,
        ..Desktop::default()
    }
}

fn content(doc: &str) -> DesktopTileContentMessage {
    DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: PLAN.into(),
        content: doc.into(),
        ..DesktopTileContentMessage::new()
    }
}

/// Lets a pending save go.
fn pause(world: &mut World) {
    world.advance(Duration::from_secs(1));
    world.settle();
}

/// Selects columns `range` of `DOC`'s paragraph line (line 2) via keyboard gestures on the
/// unified editor, as a user selecting in a markdown tile would.
fn select_doc(world: &mut World, range: std::ops::Range<usize>) {
    world.gesture(|app| {
        app.click(Target::key("notebook.tile.m.editor.line.2"));
        app.press("home");
        for _ in 0..range.start {
            app.press("right");
        }
        for _ in range.start..range.end {
            app.press("shift+right");
        }
    });
    world.settle();
}

/// Selects bytes `range` of a read-only seed tile's block `block`.
fn select(world: &mut World, block: &str, range: std::ops::Range<usize>) {
    let at = format!("tile.m.document.md/{block}");
    world.gesture(move |app| app.update(move |_, tx| tx.select_text(at, range)));
    world.settle();
}

fn editor_toolbar(world: &World) -> bool {
    world
        .screen()
        .find(Target::key("notebook.tile.m.editor.delete-chip"))
        .is_some()
}

fn toolbar(world: &World) -> bool {
    world
        .screen()
        .find(Target::key("tile.m.document.toolbar"))
        .is_some()
}

fn click_editor(world: &mut World, part: &str) {
    let key = format!("notebook.tile.m.editor.{part}");
    world.gesture(|app| app.click(Target::key(key)));
    world.settle();
}

fn click(world: &mut World, part: &str) {
    let key = format!("tile.m.document.{part}");
    world.gesture(|app| app.click(Target::key(key)));
    world.settle();
}

fn marks(kept: &Shared) -> Vec<Value> {
    kept.lock().unwrap().marks.clone()
}

/// Drags across the document's paragraph from `from` to `to`, fractions of its width along
/// its first line, and lets go.
fn select_in_paragraph(world: &mut World, from: f32, to: f32) {
    let [x, y, w, _] = world
        .screen()
        .bounds(Target::role("label").name("Cache the tile layout before the first paint."))
        .unwrap_or_else(|| panic!("no paragraph:\n{}", world.screen()));
    let line = y + 8.0;
    world.gesture(|app| {
        app.drag_from((x + w * from, line), (x + w * to, line));
        app.release((x + w * to, line));
    });
    world.settle();
}

#[test]
fn a_passage_selected_in_a_document_is_labelled_from_the_toolbar_and_kept_in_the_daemons_draft() {
    let (mut world, kept) = start();
    let read = world.daemon.sent_of("markdown_annotations_get");
    assert_eq!(read.len(), 1);
    assert_eq!(
        (
            read[0]["document_uri"].as_str(),
            read[0]["source_kind"].as_str(),
            read[0]["path"].as_str()
        ),
        (
            Some("attn://file/%2Fwork%2Fa%2Fplan.md"),
            Some("file"),
            Some(PLAN)
        )
    );

    select_in_paragraph(&mut world, 0.15, 0.6);
    click_editor(&mut world, "label.i-agree");
    pause(&mut world);

    let marks = marks(&kept);
    let [mark] = marks.as_slice() else {
        panic!("one mark: {marks:?}")
    };
    let anchor = &mark["anchor"];
    let exact = anchor["exact"].as_str().unwrap_or_default();
    assert!(!exact.is_empty() && DOC.contains(exact), "{anchor}");
    assert_eq!(
        (
            mark["type"].as_str(),
            mark["quick_label_id"].as_str(),
            mark["quick_label_text"].as_str()
        ),
        (Some("comment"), Some("i-agree"), Some("👍 I agree"))
    );
    assert_eq!(
        (anchor["block_id"].as_str(), anchor["start_line"].as_i64()),
        (Some("b1-paragraph"), Some(3))
    );
    assert!(!editor_toolbar(&world), "the toolbar closed");
    let mark_id = mark["id"].as_str().unwrap();
    world.gesture(|app| {
        app.press("left");
    });
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key(format!(
                "notebook.tile.m.editor.mark-card.{mark_id}"
            )))
            .is_some(),
        "the mark inspects over {exact:?}:\n{}",
        world.screen()
    );
}

/// A document's content hash: FNV-1a over UTF-16 units, low byte first.
fn content_hash(source: &str) -> String {
    let mut hash: u32 = 0x811c_9dc5;
    for unit in source.encode_utf16() {
        for byte in [unit & 0xff, unit >> 8] {
            hash ^= u32::from(byte);
            hash = hash.wrapping_mul(0x0100_0193);
        }
    }
    format!("{hash:08x}")
}

/// A mark the daemon already holds on DOC's words `exact`.
fn held(id: &str, kind: &str, exact: &str, text: Option<&str>) -> Value {
    let paragraph = "Cache the tile layout before the first paint.";
    let start = paragraph.find(exact).unwrap();
    let end = start + exact.len();
    json!({
        "id": id,
        "type": kind,
        "text": text,
        "created_at": 1,
        "anchor": {
            "block_id": "b1-paragraph",
            "start_line": 3,
            "end_line": 3,
            "exact": exact,
            "prefix": &paragraph[start.saturating_sub(32)..start],
            "suffix": &paragraph[end..],
            "start": start,
            "end": end,
            "content_hash": content_hash(DOC),
        },
    })
}

fn holding(marks: Vec<Value>) -> Kept {
    Kept {
        marks,
        generation: 1,
        ..Kept::default()
    }
}

fn label_of(world: &World, part: &str) -> Option<String> {
    world
        .screen()
        .find(Target::key(format!("tile.m.document.{part}")))
        .and_then(|n| n.name)
}

fn description_of(world: &World, part: &str) -> Option<String> {
    world
        .screen()
        .find(Target::key(format!("tile.m.document.{part}")))
        .and_then(|n| n.description)
}

fn ctrl_enter() -> rune::KeyEvent {
    rune::KeyEvent {
        key: rune::Key::Enter,
        mods: rune::Mods {
            ctrl: true,
            ..rune::Mods::default()
        },
    }
}

fn escape(world: &mut World) {
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        })
    });
    world.settle();
}

#[test]
fn delete_strikes_exactly_the_selected_words_and_a_selection_loses_the_whitespace_at_its_edges() {
    let (mut world, kept) = start();
    select_doc(&mut world, 9..22);
    assert!(editor_toolbar(&world));
    click_editor(&mut world, "delete-chip");
    pause(&mut world);
    assert!(
        !editor_toolbar(&world)
            && world
                .screen()
                .find(Target::key("notebook.tile.m.comment.field"))
                .is_none()
    );
    let marks = marks(&kept);
    assert_eq!(marks.len(), 1);
    assert_eq!(
        (
            marks[0]["type"].as_str(),
            marks[0]["anchor"]["exact"].as_str()
        ),
        (Some("deletion"), Some("tile layout"))
    );
    assert_eq!(
        (
            marks[0]["anchor"]["start"].as_i64(),
            marks[0]["anchor"]["end"].as_i64()
        ),
        (Some(10), Some(21))
    );
    assert!(marks[0].get("text").is_none_or(Value::is_null));
    let struck: Vec<_> = world.struck();
    assert_eq!(
        struck,
        [(
            "Cache the tile layout before the first paint.".to_owned(),
            vec![[10, 21]]
        )],
        "a line runs through the deleted words"
    );

    select_doc(&mut world, 9..10);
    assert!(!editor_toolbar(&world), "whitespace alone opens nothing");
}

/// Drags across the line `line` of a code block from its start to past its end, scrolling the
/// document until the line is in view.
fn select_code_line(world: &mut World, line: &str) {
    let row = |world: &World| {
        let text = world
            .screen()
            .all(Target::role("label"))
            .into_iter()
            .find(|n| {
                n.name
                    .as_deref()
                    .is_some_and(|t| t.lines().any(|l| l == line))
            })
            .unwrap_or_else(|| panic!("no code text holds {line:?}:\n{}", world.screen()));
        let name = text.name.clone().unwrap();
        let n = name.lines().position(|l| l == line).unwrap();
        let [x, y, w, h] = world
            .screen()
            .bounds(Target::role("label").name(name.clone()))
            .unwrap();
        let pitch = h / name.lines().count() as f32;
        (x, y + pitch * (n as f32 + 0.5), w)
    };
    let view = 260.0..850.0;
    for _ in 0..100 {
        let (x, y, _) = row(world);
        if view.contains(&y) {
            break;
        }
        let dy = if y < view.start { 120.0 } else { -120.0 };
        world.gesture(|app| app.runtime.wheel(x + 4.0, 450.0, dy));
        world.settle();
        if row(world).1 == y {
            break;
        }
    }
    let (x, y, w) = row(world);
    assert!(view.contains(&y), "{line:?} at {y} scrolled into view");
    world.gesture(|app| {
        app.drag_from((x + 1.0, y), (x + w - 2.0, y));
        app.release((x + w - 2.0, y));
    });
    world.settle();
}

#[test]
fn a_line_selected_deep_in_long_code_blocks_anchors_to_that_line() {
    let lines =
        |name: &str, n: usize| -> String { (1..=n).map(|i| format!("{name}_{i:02}\n")).collect() };
    let (first, second) = (lines("alpha", 40), lines("beta", 70));
    let doc = format!("# Plan\n\n```text\n{first}```\n\n```text\n{second}```\n");
    let (mut world, kept) = start_with(
        &doc,
        Kept {
            seed: Some(Some("s-a")),
            ..Kept::default()
        },
    );
    let picks = [
        ("alpha_33", "b1-code", &first),
        ("alpha_02", "b1-code", &first),
        ("beta_66", "b2-code", &second),
        ("beta_40", "b2-code", &second),
    ];
    for (line, _, _) in picks {
        select_code_line(&mut world, line);
        click(&mut world, "toolbar.label.this-is-wrong");
        pause(&mut world);
    }
    let seed_marks = marks(&kept);
    let anchors: Vec<_> = seed_marks
        .iter()
        .map(|m| {
            let a = &m["anchor"];
            (
                a["block_id"].as_str().unwrap().to_owned(),
                a["exact"].as_str().unwrap().to_owned(),
                a["start"].as_i64().unwrap(),
            )
        })
        .collect();
    let expected: Vec<_> = picks
        .iter()
        .map(|(line, block, code)| {
            let at = code.find(&format!("{line}\n")).unwrap();
            ((*block).to_owned(), (*line).to_owned(), at as i64)
        })
        .collect();
    assert_eq!(anchors, expected);

    let (mut doc_world, doc_kept) = start_with(&doc, Kept::default());
    doc_world.gesture(|app| {
        app.click(Target::key("notebook.tile.m.editor.line.2"));
        for _ in 0..33 {
            app.press("down");
        }
        app.press("shift+end");
    });
    doc_world.settle();
    click_editor(&mut doc_world, "label.this-is-wrong");
    pause(&mut doc_world);
    let doc_marks = marks(&doc_kept);
    assert_eq!(doc_marks.len(), 1, "{doc_marks:?}");
    assert_eq!(
        (
            doc_marks[0]["anchor"]["block_id"].as_str(),
            doc_marks[0]["anchor"]["exact"].as_str(),
            doc_marks[0]["anchor"]["start"].as_i64(),
        ),
        (
            Some("b1-code"),
            Some("alpha_33"),
            Some(first.find("alpha_33\n").unwrap() as i64),
        )
    );
}

#[test]
fn typing_over_a_selection_writes_a_comment_that_saves_only_with_words_and_waits_for_its_passage() {
    let (mut world, kept) = start_with(
        DOC,
        Kept {
            seed: Some(Some("s-a")),
            ..Kept::default()
        },
    );
    let composing = |world: &World| {
        world
            .screen()
            .find(Target::key("tile.m.document.composer"))
            .is_some()
    };
    for chord in ["ctrl+h", "alt+h", "cmd+h", "tab", "enter", "left"] {
        select(&mut world, "b1", 10..21);
        world.gesture(|app| app.press(chord));
        world.settle();
        assert!(!composing(&world), "{chord} starts no comment");
        escape(&mut world);
    }
    select(&mut world, "b1", 10..21);
    world.gesture(|app| app.type_text("N"));
    world.settle();
    world.gesture(|app| app.type_text("ice"));
    world.settle();
    let field = world
        .screen()
        .get(Target::key("tile.m.document.composer.field"));
    assert_eq!(field.value.as_deref(), Some("Nice"));
    let heading: Vec<String> = world
        .screen()
        .descendants(Target::key("tile.m.document.composer"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect();
    assert!(
        heading.iter().any(|h| h == "\"tile layout\""),
        "the box quotes its passage: {heading:?}"
    );
    world.gesture(|app| app.key(ctrl_enter()));
    pause(&mut world);
    assert_eq!(marks(&kept)[0]["text"].as_str(), Some("Nice"));
    assert!(
        world
            .screen()
            .find(Target::key("tile.m.document.composer"))
            .is_none()
    );

    select(&mut world, "b1", 33..44);
    click(&mut world, "toolbar.comment");
    click(&mut world, "composer.save");
    assert!(
        world
            .screen()
            .find(Target::key("tile.m.document.composer"))
            .is_some(),
        "an empty comment does not save"
    );
    click(&mut world, "composer.field");
    world.gesture(|app| app.type_text("half a thought"));
    world.settle();
    escape(&mut world);
    pause(&mut world);
    assert_eq!(marks(&kept).len(), 1, "Escape discards the composer");

    select(&mut world, "b1", 33..44);
    click(&mut world, "toolbar.comment");
    assert_eq!(
        world
            .screen()
            .get(Target::key("tile.m.document.composer.field"))
            .value
            .as_deref(),
        Some("half a thought")
    );
    escape(&mut world);
    select(&mut world, "b1", 0..5);
    click(&mut world, "toolbar.comment");
    assert_eq!(
        world
            .screen()
            .get(Target::key("tile.m.document.composer.field"))
            .value
            .as_deref()
            .unwrap_or_default(),
        ""
    );

    let (mut doc_world, doc_kept) = start();
    select_doc(&mut doc_world, 10..21);
    click_editor(&mut doc_world, "comment-chip");
    doc_world.gesture(|app| {
        app.type_text("Inline note");
        app.press("enter");
    });
    pause(&mut doc_world);
    assert_eq!(marks(&doc_kept)[0]["text"].as_str(), Some("Inline note"));
    select_doc(&mut doc_world, 10..21);
    doc_world.gesture(|app| app.type_text("pane size"));
    doc_world.settle();
    assert!(
        doc_world
            .screen()
            .find(Target::role("label").name("Cache the pane size before the first paint."))
            .is_some(),
        "typing over a selection in a unified markdown tile edits the prose directly"
    );
}

#[test]
fn a_right_click_in_the_overall_note_offers_to_paste_into_it() {
    let (mut world, _) = start();
    click(&mut world, "overall");
    let field = Target::key("tile.m.document.composer.field");
    world.clipboard.set_text("read twice");
    world.gesture(|app| app.right_click(field.clone()));
    world.gesture(|app| app.click(Target::role("menu-item").name("Paste")));
    let note = world.screen().get(field);
    assert_eq!(note.value.as_deref(), Some("read twice"));
}

#[test]
fn review_notes_list_marks_in_reading_order_and_remove_or_clear_them() {
    let (mut world, kept) = start_with(
        DOC,
        holding(vec![
            json!({ "id": "g", "type": "global", "text": "Overall fine", "created_at": 5 }),
            held("late", "comment", "first paint", Some("Measure it")),
            held("early", "deletion", "tile layout", None),
        ]),
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("tile.m.document.notes"))
            .name
            .as_deref(),
        Some("Notes 3")
    );
    click(&mut world, "notes");
    let cards: Vec<String> = world
        .screen()
        .descendants(Target::key("tile.m.document.notes.dialog"))
        .into_iter()
        .filter(|n| n.key.as_deref().is_some_and(|k| k.contains(".notes.card.")))
        .filter_map(|n| n.key)
        .collect();
    assert_eq!(
        cards,
        [
            "tile.m.document.notes.card.early",
            "tile.m.document.notes.card.late",
            "tile.m.document.notes.card.g"
        ]
    );

    click(&mut world, "notes.remove.late");
    pause(&mut world);
    assert_eq!(marks(&kept).len(), 2);
    assert_eq!(
        world
            .daemon
            .sent_of("markdown_annotations_save")
            .last()
            .unwrap()["removed_ids"],
        json!(["late"])
    );

    click(&mut world, "notes.clear");
    assert_eq!(label_of(&world, "notes.clear").as_deref(), Some("Confirm?"));
    world.advance(Duration::from_secs(4));
    world.settle();
    assert_eq!(
        label_of(&world, "notes.clear").as_deref(),
        Some("Clear all"),
        "the confirm disarms"
    );
    click(&mut world, "notes.clear");
    click(&mut world, "notes.clear");
    world.settle();
    assert!(marks(&kept).is_empty());
    let shown: Vec<String> = world
        .screen()
        .descendants(Target::key("tile.m.document.notes.dialog"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect();
    assert!(
        shown.iter().any(|t| t == "No annotations yet."),
        "{shown:?}"
    );
}

#[test]
fn held_marks_paint_without_saving_and_follow_their_words_when_the_document_changes() {
    let (mut world, kept) = start_with(
        DOC,
        holding(vec![held("m1", "comment", "tile layout", Some("why"))]),
    );
    pause(&mut world);
    assert!(
        world.daemon.sent_of("markdown_annotations_save").is_empty(),
        "nothing changed here"
    );
    world.gesture(|app| {
        app.click(Target::key("notebook.tile.m.editor.line.2"));
        app.press("home");
        for _ in 0..12 {
            app.press("right");
        }
    });
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.editor.mark-card.m1"))
            .is_some(),
        "{}",
        world.screen()
    );

    world.daemon.emit(content(&format!("Intro line.\n\n{DOC}")));
    world.settle();
    pause(&mut world);
    let anchor = marks(&kept)[0]["anchor"].clone();
    assert_eq!(
        (anchor["start_line"].as_i64(), anchor["block_id"].as_str()),
        (Some(5), Some("b2-paragraph")),
        "{anchor}"
    );

    world.daemon.emit(content("# Plan\n\nPaint first.\n"));
    world.settle();
    click(&mut world, "notes");
    let shown: Vec<String> = world
        .screen()
        .descendants(Target::key("tile.m.document.notes.dialog"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect();
    assert!(
        shown.iter().any(|t| t == "⚠ moved") && shown.iter().any(|t| t == "~line 5 (moved)"),
        "{shown:?}"
    );
    world.gesture(|app| app.click(Target::key("tile.m.document.notes.card.m1")));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("notebook.tile.m.editor.mark-card.m1"))
            .is_none()
    );
}

#[test]
fn nothing_is_saved_until_the_draft_is_read_and_a_refused_read_or_save_is_tried_again() {
    let (mut world, kept) = start_with(
        DOC,
        Kept {
            refuse_reads: 1,
            refuse_saves: 1,
            ..holding(vec![held("m1", "comment", "first paint", Some("hm"))])
        },
    );
    select_doc(&mut world, 10..21);
    click_editor(&mut world, "delete-chip");
    pause(&mut world);
    assert!(
        world.daemon.sent_of("markdown_annotations_save").is_empty(),
        "not before the draft is read"
    );
    world.advance(Duration::from_secs(2));
    world.settle();
    pause(&mut world);
    assert_eq!(world.daemon.sent_of("markdown_annotations_get").len(), 2);
    assert_eq!(
        world.daemon.sent_of("markdown_annotations_save").len(),
        1,
        "the first save was refused"
    );
    world.advance(Duration::from_secs(5));
    world.settle();
    let marks = marks(&kept);
    assert_eq!(
        marks.len(),
        2,
        "the held mark and the one made meanwhile: {marks:?}"
    );
}

#[test]
fn the_draft_is_read_again_when_the_daemon_says_it_changed() {
    let (mut world, kept) = start();
    kept.lock().unwrap().marks.push(held(
        "agent",
        "comment",
        "first paint",
        Some("from elsewhere"),
    ));
    kept.lock().unwrap().generation = 4;
    world.daemon.emit(DesktopTileContentMessage {
        annotations_generation: Some(4),
        ..content(DOC)
    });
    world.settle();
    assert_eq!(world.daemon.sent_of("markdown_annotations_get").len(), 2);
    assert_eq!(
        world
            .screen()
            .get(Target::key("tile.m.document.notes"))
            .name
            .as_deref(),
        Some("Notes 1")
    );
}

#[test]
fn send_or_its_key_delivers_to_the_bound_session_then_says_sent_and_offers_the_destination_again() {
    let (mut world, kept) = start_with(
        DOC,
        holding(vec![held("m1", "comment", "first paint", Some("hm"))]),
    );
    assert_eq!(
        label_of(&world, "send").as_deref(),
        Some("Send 1 to Agent a")
    );
    select_doc(&mut world, 10..21);
    click_editor(&mut world, "delete-chip");
    click(&mut world, "send");
    let drafted: Vec<String> = world
        .daemon
        .sent()
        .iter()
        .filter_map(|r| r["cmd"].as_str())
        .filter(|cmd| cmd.starts_with("markdown_annotations_"))
        .map(str::to_owned)
        .collect();
    assert_eq!(
        drafted,
        [
            "markdown_annotations_get",
            "markdown_annotations_save",
            "markdown_annotations_submit"
        ],
        "the edit made just before Send is saved first, and nothing is read or saved after"
    );
    let submitted = world.daemon.sent_of("markdown_annotations_submit");
    assert_eq!(submitted.len(), 1);
    assert_eq!(
        (
            submitted[0]["target_session_id"].as_str(),
            submitted[0]["path"].as_str()
        ),
        (Some("s-a"), Some(PLAN))
    );
    assert_eq!(label_of(&world, "send").as_deref(), Some("Sent ✓"));
    assert!(marks(&kept).is_empty());
    world.advance(Duration::from_secs(5));
    world.settle();
    assert_eq!(
        world.daemon.sent_of("markdown_annotations_save").len()
            + world.daemon.sent_of("markdown_annotations_get").len(),
        2,
        "delivery leaves nothing to read again or save"
    );
    assert_eq!(
        label_of(&world, "send.to").as_deref(),
        Some("Annotation destination: Agent a")
    );

    select_doc(&mut world, 22..28);
    click_editor(&mut world, "delete-chip");
    world.gesture(|app| app.click(Target::key("tile.m")));
    world.settle();
    let chord = if mac() {
        "cmd+enter"
    } else {
        "ctrl+shift+enter"
    };
    world.gesture(|app| app.press(chord));
    world.settle();
    let submitted = world.daemon.sent_of("markdown_annotations_submit");
    assert_eq!(
        submitted
            .iter()
            .map(|r| r["target_session_id"].as_str())
            .collect::<Vec<_>>(),
        [Some("s-a"), Some("s-a")]
    );
}

#[test]
fn a_send_the_session_could_not_take_keeps_the_marks_and_says_why() {
    for (status, error, label, status_line) in [
        (
            "skipped_pending_approval",
            None,
            "! Approval needed to Agent a",
            "Target is waiting for approval — not sent",
        ),
        (
            "error",
            Some("The session is gone"),
            "! Send failed to Agent a",
            "The session is gone",
        ),
    ] {
        let (mut world, kept) = start_with(
            DOC,
            Kept {
                submit: Some((status, error)),
                ..holding(vec![held("m1", "comment", "first paint", Some("hm"))])
            },
        );
        click(&mut world, "send");
        assert_eq!(label_of(&world, "send").as_deref(), Some(label), "{status}");
        assert_eq!(
            description_of(&world, "send").as_deref(),
            Some(status_line),
            "{status}"
        );
        assert_eq!(marks(&kept).len(), 1, "{status}");
    }
}

#[test]
fn the_destination_menu_lists_the_desktops_sessions_and_retargets_the_tile_at_once() {
    let (mut world, _) = start_with(
        DOC,
        holding(vec![held("m1", "comment", "first paint", Some("hm"))]),
    );
    world.daemon.emit(attn_protocol::SessionsUpdatedMessage {
        sessions: Some(vec![
            attn_protocol::Session {
                id: attn_protocol::SessionID::new("s-a"),
                label: "Agent a".into(),
                directory: "/work/a".into(),
                profile_id: ProfileID::new("work"),
                state: attn_protocol::SessionState::Idle,
                ..attn_protocol::Session::default()
            },
            attn_protocol::Session {
                id: attn_protocol::SessionID::new("s-b"),
                label: "Agent b".into(),
                directory: "/work/b".into(),
                profile_id: ProfileID::new("work"),
                state: attn_protocol::SessionState::PendingApproval,
                ..attn_protocol::Session::default()
            },
            attn_protocol::Session {
                id: attn_protocol::SessionID::new("s-c"),
                label: "Agent c".into(),
                directory: "/work/c".into(),
                profile_id: ProfileID::new("work"),
                state: attn_protocol::SessionState::Idle,
                ..attn_protocol::Session::default()
            },
            attn_protocol::Session {
                id: attn_protocol::SessionID::new("s-other-profile"),
                label: "Other profile".into(),
                directory: "/personal/a".into(),
                profile_id: ProfileID::new("personal"),
                state: attn_protocol::SessionState::Idle,
                ..attn_protocol::Session::default()
            },
        ]),
        ..attn_protocol::SessionsUpdatedMessage::new()
    });
    world.settle();
    click(&mut world, "send.menu");
    let items: Vec<(String, Vec<String>)> = world
        .screen()
        .descendants(Target::key("tile.m.document.send.menu.list-menu"))
        .into_iter()
        .filter(|n| n.role == "menu-item-check-box")
        .map(|n| (n.name.unwrap_or_default(), n.states))
        .collect();
    assert_eq!(
        items.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        ["Agent a", "Agent b", "Agent c"]
    );
    assert!(items[0].1.iter().any(|s| s == "checked"));
    let waiting = world
        .screen()
        .get(Target::key("tile.m.document.send.menu.1"))
        .description;
    assert_eq!(
        waiting.as_deref(),
        Some("approval"),
        "Agent b waits for an approval"
    );

    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key: rune::Key::Down,
            mods: rune::Mods::default(),
        })
    });
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key: rune::Key::Down,
            mods: rune::Mods::default(),
        })
    });
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key: rune::Key::Enter,
            mods: rune::Mods::default(),
        })
    });
    world.settle();
    let retarget = world.daemon.sent_of("desktop_update_tile");
    assert_eq!(
        (
            retarget[0]["tile_id"].as_str(),
            retarget[0]["tile_session_id"].as_str()
        ),
        (Some("m"), Some("s-b"))
    );
    assert_eq!(
        label_of(&world, "send").as_deref(),
        Some("Send 1 to Agent b")
    );
    click(&mut world, "send");
    assert_eq!(
        world.daemon.sent_of("markdown_annotations_submit")[0]["target_session_id"].as_str(),
        Some("s-b")
    );
}

#[test]
fn a_refused_retarget_sends_where_the_tile_is_bound_and_a_tile_bound_elsewhere_has_no_session() {
    let (mut world, _) = start_with(
        DOC,
        holding(vec![held("m1", "comment", "first paint", Some("hm"))]),
    );
    world.daemon.on("desktop_update_tile", |r| json!({ "event": "desktop_update_tile_result", "request_id": r["request_id"], "success": false, "error": "no" }));
    click(&mut world, "send.menu");
    click(&mut world, "send.menu.1");
    assert_eq!(
        label_of(&world, "send").as_deref(),
        Some("Send 1 to Agent a")
    );

    let (mut world, _) = start_with(
        DOC,
        Kept {
            bound: Some("s-gone"),
            ..holding(vec![held("m1", "comment", "first paint", Some("hm"))])
        },
    );
    let send = world.screen().get(Target::key("tile.m.document.send"));
    assert_eq!(send.name.as_deref(), Some("Send 1 to No session"));
    assert!(send.states.iter().any(|s| s == "disabled"));

    let [x, y, w, h] = world
        .screen()
        .bounds(Target::key("tile.m.document.send"))
        .unwrap();
    world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
    world.advance(Duration::from_secs(2));
    assert!(
        world
            .screen()
            .find(Target::role("tooltip").name("Choose a session before sending annotations"))
            .is_some(),
        "the disabled send says why under the pointer:\n{}",
        world.screen()
    );
    click(&mut world, "send");
    assert!(
        world
            .daemon
            .sent_of("markdown_annotations_submit")
            .is_empty()
    );
}

#[test]
fn a_mark_made_just_before_its_tile_closes_is_still_saved() {
    let (mut world, kept) = start();
    select_doc(&mut world, 9..22);
    click_editor(&mut world, "delete-chip");
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        },
        desktops: vec![desktop(row(vec![pane("a"), pane("b")]), 2)],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    assert!(world.screen().find(Target::key("tile.m")).is_none());
    pause(&mut world);
    let marks = marks(&kept);
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0]["anchor"]["exact"].as_str(), Some("tile layout"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_empty_comment_box_closes_on_a_press_outside_it_and_one_with_words_stays() {
    let (mut world, _) = start();
    let composer = |world: &World| {
        world
            .screen()
            .find(Target::key("tile.m.document.composer"))
            .is_some()
    };
    let [x, y, _, _] = world
        .screen()
        .bounds(Target::role("label").name("Cache the tile layout before the first paint."))
        .unwrap();
    let press_document = |world: &mut World| world.gesture(|app| app.click_at((x + 4.0, y + 8.0)));
    click(&mut world, "overall");
    assert!(composer(&world));
    press_document(&mut world);
    assert!(!composer(&world), "an empty box closes");

    click(&mut world, "overall");
    world.gesture(|app| app.type_text("Ship it"));
    press_document(&mut world);
    assert!(composer(&world), "a box with words stays");
    let field = world
        .screen()
        .get(Target::key("tile.m.document.composer.field"));
    assert_eq!(field.value.as_deref(), Some("Ship it"));
    world.gesture(|app| app.click(Target::key("sidebar.session.s-b")));
    assert_eq!(
        world
            .daemon
            .sent_of("desktop_show_session")
            .last()
            .map(|r| r["session_id"].clone()),
        Some("s-b".into()),
        "the press outside lands"
    );
    assert!(composer(&world), "and the box with words still stays");
    click(&mut world, "composer.field");
    escape(&mut world);
    assert!(!composer(&world));
    world.advance(Duration::from_secs(7));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_document_in_its_own_window_is_annotated_and_sent_as_in_the_main_window() {
    let (mut world, kept) = start_with(
        DOC,
        Kept {
            popped: true,
            ..holding(vec![held("m1", "comment", "first paint", Some("hm"))])
        },
    );
    let windows = world.tile_windows();
    assert_eq!(windows.len(), 1, "{windows:?}");
    let window = windows[0].key.clone();
    let label = |world: &World, part: &str| {
        world
            .tile_screen(&window)
            .find(Target::key(format!("tile.m.document.{part}")))
            .and_then(|e| e.name.clone())
    };
    assert_eq!(
        label(&world, "send").as_deref(),
        Some("Send 1 to Agent a"),
        "the draft is read in the tile window:\n{}",
        world.tile_screen(&window)
    );

    world.tile_gesture(&window, |app| {
        app.click(Target::key("notebook.tile.m.editor.line.2"));
        app.press("home");
        for _ in 0..10 {
            app.press("right");
        }
        for _ in 10..21 {
            app.press("shift+right");
        }
    });
    assert!(
        world
            .tile_screen(&window)
            .find(Target::key("notebook.tile.m.editor.delete-chip"))
            .is_some(),
        "{}",
        world.tile_screen(&window)
    );
    world.tile_gesture(&window, |app| {
        app.click(Target::key("notebook.tile.m.editor.delete-chip"))
    });
    pause(&mut world);
    let kept_marks = marks(&kept);
    assert_eq!(kept_marks.len(), 2, "{kept_marks:?}");
    assert!(
        kept_marks
            .iter()
            .any(|m| m["type"] == "deletion" && m["anchor"]["exact"] == "tile layout")
    );
    assert_eq!(label(&world, "send").as_deref(), Some("Send 2 to Agent a"));

    world.tile_gesture(&window, |app| {
        app.click(Target::key("tile.m.document.send"))
    });
    let submitted = world.daemon.sent_of("markdown_annotations_submit");
    assert_eq!(submitted.len(), 1);
    assert_eq!(submitted[0]["target_session_id"].as_str(), Some("s-a"));
    assert_eq!(label(&world, "send").as_deref(), Some("Sent ✓"));
    assert!(marks(&kept).is_empty());
    world.advance(Duration::from_secs(5));
    assert!(world.tile_windows_are_at_rest());
}

#[test]
fn a_comment_box_stays_with_its_document_when_the_desktop_changes() {
    let (mut world, _) = start();
    let arrange = |world: &mut World, current: &str| {
        let mut away = desktop(row(vec![pane("c")]), 1);
        away.id = "work/desktop_2".into();
        away.name = "Desktop 2".into();
        away.shortcut_slot = Some(2);
        away.order_key = "2".into();
        away.active_pane_id = "c".into();
        away.panes = vec![DesktopPane {
            desktop_id: away.id.clone(),
            pane_id: "c".into(),
            runtime_id: attn_protocol::TerminalID::new("r-c"),
            session_id: attn_protocol::SessionID::new("s-b"),
            kind: attn_protocol::LayoutPaneKind::Agent,
            ..DesktopPane::default()
        }];
        let mut here = desktop(
            row(vec![
                pane("a"),
                pane("b"),
                json!({
                    "type": "tile",
                    "tile_id": "m",
                    "tile_kind": "markdown",
                    "tile_params": json!({ "path": PLAN }).to_string(),
                    "tile_session_id": "s-a",
                }),
            ]),
            1,
        );
        here.active_pane_id = "m".into();
        world.daemon.emit(ProfileArrangementChangedMessage {
            profile: Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: current.into(),
                ..Profile::default()
            },
            desktops: vec![here, away],
            ..ProfileArrangementChangedMessage::new()
        });
        world.settle();
    };
    let comment_field = |world: &World| {
        world
            .screen()
            .find(Target::key("notebook.tile.m.comment.field"))
    };
    let typed_into = |world: &World| -> Vec<String> {
        world
            .daemon
            .sent_of("pty_input")
            .iter()
            .map(|m| m["id"].as_str().unwrap_or_default().to_owned())
            .collect()
    };

    select_doc(&mut world, 10..21);
    click_editor(&mut world, "comment-chip");
    world.gesture(|app| app.type_text("Nice"));
    world.settle();
    assert!(comment_field(&world).is_some());

    arrange(&mut world, "work/desktop_2");
    assert!(
        comment_field(&world).is_none(),
        "the box leaves with its document:\n{}",
        world.screen()
    );
    world.gesture(|app| app.type_text("x"));
    world.settle();
    assert_eq!(typed_into(&world), ["r-c"], "keys go to the desktop shown");

    arrange(&mut world, "work/desktop_1");
    let field = comment_field(&world).expect("the box comes back with its document");
    assert_eq!(field.value.as_deref(), Some("Nice"));
    assert!(field.is("focused"), "the box holds the keyboard again");
    world.gesture(|app| app.type_text("!"));
    world.settle();
    assert_eq!(
        comment_field(&world).and_then(|f| f.value).as_deref(),
        Some("Nice!")
    );
    escape(&mut world);

    select_doc(&mut world, 10..21);
    assert!(editor_toolbar(&world));
    arrange(&mut world, "work/desktop_2");
    assert!(
        !editor_toolbar(&world),
        "the toolbar leaves with its document"
    );
    world.gesture(|app| app.type_text("y"));
    world.settle();
    assert_eq!(typed_into(&world), ["r-c", "r-c"]);
    arrange(&mut world, "work/desktop_1");
    assert!(
        comment_field(&world).is_none(),
        "a key typed on another desktop starts no comment"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_seeds_marks_go_to_its_tender_or_onto_the_seed_as_a_note() {
    let (mut world, kept) = start_with(
        DOC,
        Kept {
            seed: Some(None),
            ..Kept::default()
        },
    );
    select(&mut world, "b1", 10..21);
    assert!(
        toolbar(&world),
        "a passage of the seed's body opens the toolbar"
    );
    click(&mut world, "toolbar.delete");
    pause(&mut world);
    let saved = world.daemon.sent_of("markdown_annotations_save");
    assert_eq!(
        (
            saved[0]["document_uri"].as_str(),
            saved[0]["source_kind"].as_str(),
            saved[0]["seed_id"].as_str()
        ),
        (Some("attn://seed/s-plan"), Some("seed"), Some("s-plan"))
    );
    assert_eq!(
        marks(&kept)[0]["anchor"]["exact"].as_str(),
        Some("tile layout")
    );
    assert_eq!(
        label_of(&world, "send").as_deref(),
        Some("Note on seed 1"),
        "a seed nobody tends offers only the note"
    );
    assert!(
        world
            .screen()
            .find(Target::key("tile.m.document.send.menu"))
            .is_none()
    );
    click(&mut world, "send");
    let submitted = world.daemon.sent_of("markdown_annotations_submit");
    assert_eq!(
        (
            submitted[0]["target_seed_id"].as_str(),
            submitted[0]["target_session_id"].as_str()
        ),
        (Some("s-plan"), None)
    );
    assert_eq!(label_of(&world, "send").as_deref(), Some("Noted ✓"));
    assert_eq!(
        world
            .screen()
            .descendants(Target::key("tile.m"))
            .iter()
            .filter(|n| n.name.as_deref() == Some("Noted ✓"))
            .count(),
        1,
        "the header says it once"
    );

    let (mut world, _) = start_with(
        DOC,
        Kept {
            seed: Some(Some("s-b")),
            ..Kept::default()
        },
    );
    select(&mut world, "b1", 10..21);
    click(&mut world, "toolbar.delete");
    assert_eq!(label_of(&world, "send").as_deref(), Some("Send 1"));
    click(&mut world, "send");
    let submitted = world.daemon.sent_of("markdown_annotations_submit");
    assert_eq!(
        submitted[0]["target_session_id"].as_str(),
        Some("s-b"),
        "a tended seed's marks go to its tender"
    );
    assert_eq!(label_of(&world, "send").as_deref(), Some("Sent ✓"));

    world.advance(Duration::from_secs(5));
    world.settle();
    select(&mut world, "b1", 10..21);
    click(&mut world, "toolbar.delete");
    click(&mut world, "send.menu");
    world.gesture(|app| app.click(Target::role("menu-item").name("Note on seed")));
    world.settle();
    let submitted = world.daemon.sent_of("markdown_annotations_submit");
    assert_eq!(
        submitted.last().unwrap()["target_seed_id"].as_str(),
        Some("s-plan"),
        "or onto the seed from the menu"
    );
    assert_eq!(label_of(&world, "send").as_deref(), Some("Noted ✓"));
}

#[test]
fn a_document_whose_file_went_missing_keeps_its_header_controls() {
    let (mut world, _) = start();
    world.daemon.emit(DesktopTileContentMessage {
        error: Some(format!("file not found: {PLAN}")),
        ..content("")
    });
    world.settle();
    let screen = world.screen();
    assert!(
        screen
            .find(Target::role("label").name(format!("file not found: {PLAN}").as_str()))
            .is_some(),
        "{screen}"
    );
    for part in ["overall", "notes", "send.to"] {
        assert!(
            screen
                .find(Target::key(format!("tile.m.document.{part}")))
                .is_some(),
            "{part}: {screen}"
        );
    }
}

#[test]
fn tab_from_the_notes_close_reaches_overall_note_clear_all_then_each_notes_remove() {
    let marks = (0..40)
        .map(|n| held(&format!("n{n}"), "comment", "tile layout", Some("why")))
        .collect();
    let (mut world, _) = start_with(DOC, holding(marks));
    pause(&mut world);
    click(&mut world, "notes");
    let tab = |world: &mut World, shift: bool| {
        world.gesture(|app| {
            app.key(rune::KeyEvent {
                key: rune::Key::Tab,
                mods: rune::Mods {
                    shift,
                    ..rune::Mods::default()
                },
            })
        });
        world.settle();
        world
            .screen()
            .focused()
            .and_then(|n| n.key)
            .unwrap_or_default()
    };
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("tile.m.document.notes.close")
    );
    assert_eq!(tab(&mut world, false), "tile.m.document.notes.overall");
    assert_eq!(tab(&mut world, false), "tile.m.document.notes.clear");
    assert_eq!(tab(&mut world, false), "tile.m.document.notes.remove.n0");
    assert_eq!(tab(&mut world, false), "tile.m.document.notes.remove.n1");
    assert_eq!(tab(&mut world, true), "tile.m.document.notes.remove.n0");
    assert_eq!(tab(&mut world, true), "tile.m.document.notes.clear");
    assert_eq!(tab(&mut world, true), "tile.m.document.notes.overall");
    assert_eq!(tab(&mut world, true), "tile.m.document.notes.close");
}

const EVERY_BLOCK: &str = "# Plan\n\n## Section heading text\n\nPlain paragraph text here.\n\n- Bullet item text\n- Parent item text\n  - Nested item text\n\n1. Ordered item text\n\n- [ ] Task item text\n\n> Quoted paragraph text\n\n> - Quoted list item text\n\n> [!NOTE]\n> Alert body text here\n\n| Head cell text | Other |\n|---|---|\n| Body cell text | x |\n\n```rust\nfn code_line_text() {}\n```\n\n```diff\n-removed line text\n+added line text\n```\n\n<details open>\n<summary>Summary label text</summary>\n\nDetails body text\n\n</details>\n\nFootnoted text here[^1]\n\n[^1]: Footnote body text\n";

/// Drags from the start of the text `from` to 60 points into the text `to`, scrolled to
/// where the toolbar over them clears the tile's head, and lets go.
fn drag_across(world: &mut World, from: &str, to: &str) {
    let at = |world: &World, name: &str| {
        let drawn = world.runtime().elements();
        let [x, y, _, _] = (drawn.iter())
            .find(|e| !e.exiting && e.text.as_deref() == Some(name))
            .or_else(|| {
                (drawn.iter())
                    .find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.starts_with(name)))
            })
            .map(|e| e.rect)
            .unwrap_or_else(|| panic!("no text {name:?}:\n{}", world.screen()));
        (x, y + 8.0)
    };
    for _ in 0..20 {
        let ((x, y), (_, top)) = (at(world, to), at(world, from));
        let by = match (y < 850.0, top > 160.0) {
            (true, true) => break,
            (true, false) => 120.0,
            (false, _) => -120.0,
        };
        world.gesture(|app| app.runtime.wheel(x + 4.0, 450.0, by));
        world.settle();
    }
    let ((x0, y0), (x1, y1)) = (at(world, from), at(world, to));
    world.gesture(|app| {
        app.drag_from((x0 + 2.0, y0), (x1 + 60.0, y1));
        app.release((x1 + 60.0, y1));
    });
    world.settle();
}

/// Strikes a drag from `from` into `to` and answers the anchor the mark keeps.
fn strike_across(world: &mut World, kept: &Shared, from: &str, to: &str) -> Value {
    drag_across(world, from, to);
    assert!(toolbar(world), "a drag across {from:?} opens the toolbar");
    click(world, "toolbar.delete");
    pause(world);
    marks(kept).last().unwrap()["anchor"].clone()
}

#[test]
fn a_passage_of_any_block_a_document_or_a_seed_shows_is_marked_in_its_own_block() {
    let blocks = [
        ("Section heading text", "b1-heading"),
        ("Plain paragraph text here.", "b2-paragraph"),
        ("Bullet item text", "b4-list-item"),
        ("Nested item text", "b6-list-item"),
        ("Ordered item text", "b8-list-item"),
        ("Task item text", "b10-list-item"),
        ("Quoted paragraph text", "b11-blockquote"),
        ("Quoted list item text", "b13-list-item"),
        ("Alert body text here", "b14-blockquote"),
        ("Head cell text", "b15-table"),
        ("Body cell text", "b15-table"),
        ("fn code_line_text() {}", "b16-code"),
        ("-removed line text", "b17-code"),
        ("Summary label text", "b18-details"),
        ("Details body text", "b18-details"),
        ("Footnote body text", "b22-list-item"),
    ];
    let (mut world, kept) = start_with(
        EVERY_BLOCK,
        Kept {
            seed: Some(None),
            ..Kept::default()
        },
    );
    let mut seen = Vec::new();
    for (text, _) in blocks {
        let anchor = strike_across(&mut world, &kept, text, text);
        let exact = anchor["exact"].as_str().unwrap_or_default().to_owned();
        assert!(
            !exact.is_empty() && EVERY_BLOCK.contains(exact.as_str()),
            "{text:?}: {anchor}"
        );
        seen.push((
            text,
            anchor["block_id"].as_str().unwrap_or_default().to_owned(),
        ));
    }
    let want: Vec<_> = blocks.iter().map(|(t, b)| (*t, b.to_string())).collect();
    assert_eq!(seen, want, "seed tile");

    let anchor = strike_across(&mut world, &kept, "Parent item text", "Nested item text");
    assert_eq!(
        anchor["block_id"].as_str(),
        Some("b5-list-item"),
        "a drag from an item into its nested one keeps to the item: {anchor}"
    );
    let anchor = strike_across(&mut world, &kept, "Bullet item text", "Parent item text");
    assert!(
        anchor["exact"]
            .as_str()
            .is_some_and(|e| e.starts_with("Bullet") && !e.contains("Parent")),
        "a drag across sibling items keeps to the first: {anchor}"
    );

    let (mut doc_world, doc_kept) = start_with(EVERY_BLOCK, Kept::default());
    let mut expected_count = 0usize;
    for (text, want_block) in [
        ("Section heading text", "b1-heading"),
        ("Plain paragraph text here.", "b2-paragraph"),
        ("Bullet item text", "b4-list-item"),
        ("Nested item text", "b6-list-item"),
        ("Ordered item text", "b8-list-item"),
        ("Task item text", "b10-list-item"),
        ("Quoted paragraph text", "b11-blockquote"),
        ("Quoted list item text", "b13-list-item"),
        ("Alert body text here", "b14-blockquote"),
        ("1: Footnote body text", "b22-list-item"),
    ] {
        drag_across(&mut doc_world, text, text);
        assert!(
            editor_toolbar(&doc_world),
            "dragging {text:?} opens the unified editor toolbar"
        );
        click_editor(&mut doc_world, "delete-chip");
        pause(&mut doc_world);
        expected_count += 1;
        let saved = marks(&doc_kept);
        assert_eq!(saved.len(), expected_count, "{text:?}: {saved:?}");
        let anchor = saved.last().unwrap()["anchor"].clone();
        let exact = anchor["exact"].as_str().unwrap_or_default();
        assert!(
            !exact.is_empty() && EVERY_BLOCK.contains(exact),
            "{text:?}: {anchor}"
        );
        assert_eq!(
            anchor["block_id"].as_str(),
            Some(want_block),
            "{text:?}: {anchor}"
        );
    }
    doc_world.gesture(|app| app.click(Target::role("button").name("Edit table as markdown")));
    doc_world.settle();
    drag_across(&mut doc_world, "| Head cell text", "| Head cell text");
    assert!(editor_toolbar(&doc_world), "expanded table opens toolbar");
    click_editor(&mut doc_world, "delete-chip");
    pause(&mut doc_world);
    expected_count += 1;
    let saved = marks(&doc_kept);
    assert_eq!(saved.len(), expected_count);
    assert_eq!(saved.last().unwrap()["anchor"]["block_id"], "b15-table");

    doc_world.gesture(|app| app.click(Target::role("button").name("Edit disclosure")));
    doc_world.settle();
    drag_across(&mut doc_world, "Details body text", "Details body text");
    assert!(editor_toolbar(&doc_world), "expanded details opens toolbar");
    click_editor(&mut doc_world, "delete-chip");
    pause(&mut doc_world);
    expected_count += 1;
    let saved = marks(&doc_kept);
    assert_eq!(saved.len(), expected_count);
    assert_eq!(saved.last().unwrap()["anchor"]["block_id"], "b18-details");
}

const NESTED_PASSAGES: &str = "# Plan\n\nPress `Esc` to close the list.\n\n> [!WARNING]\n> Keep the old table until the copy ends.\n\n<details>\n<summary>Why</summary>\n\nThe copy reads the old table.\n\n</details>\n\nDone in one step.[^1]\n\n[^1]: Measured on the last release.\n";

#[test]
fn a_passage_marked_past_a_keys_name_in_code_is_saved_to_its_last_word() {
    let said = "Press Esc to close the list.";
    for written in ["`Esc`", "**`Esc`**", "<kbd>Esc</kbd>"] {
        let (mut seed, kept) = start_with(
            &format!("# Plan\n\nPress {written} to close the list.\n"),
            Kept {
                seed: Some(None),
                ..Kept::default()
            },
        );
        pause(&mut seed);
        let drawn = seed.runtime().elements();
        let [x, y, w, h] = drawn
            .iter()
            .find(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.starts_with("Press")))
            .expect("the paragraph shows")
            .rect;
        let line = y + h / 2.0;
        seed.gesture(|app| {
            app.drag_from((x + 1.0, line), (x + w - 1.0, line));
            app.release((x + w - 1.0, line));
        });
        seed.settle();
        click(&mut seed, "toolbar.delete");
        pause(&mut seed);
        let saved = marks(&kept);
        assert_eq!(saved.len(), 1, "{written}");
        assert_eq!(saved[0]["anchor"]["exact"], said, "{written}");
    }
}

/// A mark saved on the words `exact` of a block of [`NESTED_PASSAGES`], which reads `said` and
/// stands on source lines `lines`.
fn saved_in(block_id: &str, lines: (i64, i64), said: &str, exact: &str) -> Value {
    let start = said.find(exact).unwrap();
    let end = start + exact.len();
    json!({
        "id": block_id,
        "type": "comment",
        "text": "why",
        "created_at": 1,
        "anchor": {
            "block_id": block_id,
            "start_line": lines.0,
            "end_line": lines.1,
            "exact": exact,
            "prefix": &said[start.saturating_sub(32)..start],
            "suffix": &said[end..said.len().min(end + 32)],
            "start": start,
            "end": end,
            "content_hash": content_hash(NESTED_PASSAGES),
        },
    })
}

#[test]
fn saved_marks_keep_their_passage_in_inline_code_alerts_folded_details_and_footnotes() {
    let saved = || {
        vec![
            saved_in(
                "b1-paragraph",
                (3, 3),
                "Press Esc to close the list.",
                "Esc to close",
            ),
            saved_in(
                "b2-blockquote",
                (5, 6),
                "Keep the old table until the copy ends.",
                "until the copy",
            ),
            saved_in(
                "b3-details",
                (8, 13),
                "Why\nThe copy reads the old table.",
                "reads the old table",
            ),
            saved_in(
                "b7-list-item",
                (17, 18),
                "Measured on the last release.",
                "last release",
            ),
        ]
    };
    let drawn = |world: &World| -> Vec<(String, String)> {
        world
            .screen()
            .descendants(Target::key("tile.m"))
            .into_iter()
            .filter_map(|n| {
                let id = n.key?.split_once("document.mark.")?.1.to_owned();
                Some((id, n.name?))
            })
            .collect()
    };
    let passage = |id: &str, words: &str| (id.to_owned(), words.to_owned());
    let (mut seed, kept) = start_with(
        NESTED_PASSAGES,
        Kept {
            seed: Some(None),
            ..holding(saved())
        },
    );
    pause(&mut seed);
    assert_eq!(marks(&kept), saved(), "a seed tile saves no mark elsewhere");
    let folded = [
        passage("b1-paragraph", "Esc to close"),
        passage("b2-blockquote", "until the copy"),
        passage("b7-list-item", "last release"),
    ];
    assert_eq!(drawn(&seed), folded);
    seed.gesture(|app| app.click(Target::role("button").name("Why")));
    seed.settle();
    assert!(
        drawn(&seed).contains(&passage("b3-details", "reads the old table")),
        "{:?}",
        drawn(&seed)
    );

    let (mut document, kept) = start_with(NESTED_PASSAGES, holding(saved()));
    pause(&mut document);
    assert_eq!(marks(&kept), saved(), "a document saves no mark elsewhere");
    click(&mut document, "notes");
    let listed: Vec<String> = document
        .screen()
        .descendants(Target::key("tile.m.document.notes.dialog"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect();
    assert!(
        !listed.iter().any(|said| said.contains("moved")),
        "{listed:?}"
    );
}

/// Two diagrams that read the same, below other fences. The second is on lines 17 to 20.
const TWO_DIAGRAMS: &str = "---\ntitle: Plan\n---\n\n```rust\nfn main() {}\n```\n\n\
    ```mermaid\nflowchart LR\n  A[Start] --> B[End]\n```\n\nBetween them.\n\n\n\
    ```mermaid\nflowchart LR\n  A[Start] --> B[End]\n```\n";

const TWO_DIAGRAM_BLOCKS: &str = r#"{"v":1,"frontmatter":"---\ntitle: Plan\n---\n\n","blocks":[
  {"id":"b_code","t":"code","attrs":{"lang":"rust"},"c":["fn main() {}"]},
  {"id":"b_one","t":"mermaid","c":["flowchart LR\n  A[Start] --> B[End]"]},
  {"id":"b_mid","t":"p","c":["Between them."]},
  {"id":"b_two","t":"mermaid","c":["flowchart LR\n  A[Start] --> B[End]"]}
]}"#;

const DIAGRAM_FENCE: &str = "```mermaid\nflowchart LR\n  A[Start] --> B[End]\n```";

fn diagram_seed(blocks: Option<&'static str>) -> (World, Shared) {
    start_with(
        TWO_DIAGRAMS,
        Kept {
            seed: Some(Some("s-b")),
            blocks,
            ..Kept::default()
        },
    )
}

fn diagram_button(nth: usize) -> String {
    let (at, _) = TWO_DIAGRAMS.match_indices(DIAGRAM_FENCE).nth(nth).unwrap();
    let end = at + DIAGRAM_FENCE.len();
    format!("tile.m.document.diagram.{at}-{end}.comment")
}

fn flowcharts(world: &World) -> Vec<[f32; 4]> {
    let mut found: Vec<[f32; 4]> = (world.runtime().elements().iter())
        .filter(|e| e.text.as_deref() == Some("Start"))
        .map(|e| e.rect)
        .collect();
    found.sort_by(|a, b| a[1].total_cmp(&b[1]));
    found
}

fn ring_of(world: &World, id: &str) -> Vec<[f32; 4]> {
    let key = format!("tile.m.document.mark.{id}");
    (world.runtime().elements().iter())
        .filter(|e| e.key.as_deref() == Some(key.as_str()))
        .map(|e| e.rect)
        .collect()
}

fn comment_field(world: &World) -> Option<attn_testkit::Node> {
    world
        .screen()
        .find(Target::key("tile.m.document.composer.field"))
}

#[test]
fn a_diagram_in_a_seed_takes_a_comment_that_names_its_own_lines_and_rings_only_it() {
    for blocks in [None, Some(TWO_DIAGRAM_BLOCKS)] {
        for by_keys in [false, true] {
            let case = format!("attn docs: {}, by keys: {by_keys}", blocks.is_some());
            let (mut world, kept) = diagram_seed(blocks);
            let drawn = flowcharts(&world);
            assert_eq!(drawn.len(), 2, "{case}: {}", world.screen());
            if by_keys {
                let [x, y, w, h] = drawn[1];
                world.gesture(|app| app.click_at((x + w / 2.0, y + h / 2.0)));
                world.gesture(|app| app.press("mod+alt+/"));
            } else {
                world.gesture(|app| app.click(Target::key(diagram_button(1))));
            }
            world.settle();
            let field =
                comment_field(&world).unwrap_or_else(|| panic!("{case}: {}", world.screen()));
            assert!(field.is("focused"), "{case}");
            world.gesture(|app| app.type_text("Why two steps?"));
            world.gesture(|app| app.press("mod+enter"));
            pause(&mut world);
            let saved = marks(&kept);
            assert_eq!(saved.len(), 1, "{case}");
            assert_eq!(saved[0]["text"], "Why two steps?", "{case}");
            assert_eq!(saved[0]["anchor"]["exact"], DIAGRAM_FENCE, "{case}");
            assert_eq!(saved[0]["anchor"]["start_line"], 17, "{case}");
            assert_eq!(saved[0]["anchor"]["end_line"], 20, "{case}");
            let ring = ring_of(&world, saved[0]["id"].as_str().unwrap());
            let drawn = flowcharts(&world);
            assert_eq!(ring.len(), 1, "{case}: {ring:?}");
            let holds =
                |at: &[f32; 4]| ring[0][1] <= at[1] && at[1] + at[3] <= ring[0][1] + ring[0][3];
            assert!(
                holds(&drawn[1]) && !holds(&drawn[0]),
                "{case}: {ring:?} {drawn:?}"
            );

            let notes = Target::key("tile.m.document.notes.dialog");
            assert!(world.screen().find(notes.clone()).is_none(), "{case}");
            let [x, y, w, h] = drawn[1];
            world.gesture(|app| app.click_at((x + w / 2.0, y + h / 2.0)));
            world.settle();
            let listed = world.screen().descendants(notes);
            assert!(
                (listed.iter()).any(|n| n.name.as_deref() == Some("Why two steps?")),
                "{case}: a press on the diagram opens its comment: {listed:?}"
            );
            world.advance(Duration::from_secs(5));
            assert!(world.runtime_is_at_rest(), "{case}");
        }
    }
}

#[test]
fn a_half_written_comment_on_a_diagram_in_a_seed_stays_when_another_diagram_is_pressed() {
    for blocks in [None, Some(TWO_DIAGRAM_BLOCKS)] {
        let case = format!("attn docs: {}", blocks.is_some());
        let (mut world, kept) = diagram_seed(blocks);
        world.gesture(|app| app.click(Target::key(diagram_button(1))));
        world.settle();
        world.gesture(|app| app.type_text("Half"));
        world.gesture(|app| app.click(Target::key(diagram_button(0))));
        world.settle();
        let field = comment_field(&world).unwrap_or_else(|| panic!("{case}: {}", world.screen()));
        assert_eq!(field.value.as_deref(), Some("Half"), "{case}");
        assert!(field.is("focused"), "{case}");
        world.gesture(|app| app.type_text(" done"));
        world.gesture(|app| app.press("mod+enter"));
        pause(&mut world);
        let saved = marks(&kept);
        assert_eq!(saved.len(), 1, "{case}");
        assert_eq!(saved[0]["text"], "Half done", "{case}");
        assert_eq!(saved[0]["anchor"]["start_line"], 17, "{case}");
    }
}

#[test]
fn a_comment_being_written_on_a_diagram_follows_it_through_an_edit_of_the_seed_and_outlives_it() {
    let (mut world, kept) = diagram_seed(None);
    let edit = |world: &mut World, rev: i64, body: &str| {
        world.daemon.emit(attn_protocol::GardenSeedsUpdatedMessage {
            profile_id: ProfileID::new("work"),
            total: 1,
            seeds: vec![attn_protocol::Seed {
                rev,
                ..plan_seed(body, Some("s-b"))
            }],
            ..attn_protocol::GardenSeedsUpdatedMessage::new()
        });
        world.settle();
    };
    let written = |world: &World| comment_field(world).and_then(|f| f.value);
    world.gesture(|app| app.click(Target::key(diagram_button(1))));
    world.settle();
    world.gesture(|app| app.type_text("Half"));
    let added = "A new paragraph.\n\n".repeat(8);
    let longer = TWO_DIAGRAMS.replacen("```rust", &format!("{added}```rust"), 1);
    edit(&mut world, 2, &longer);
    assert_eq!(written(&world).as_deref(), Some("Half"));

    edit(&mut world, 3, "The diagrams are gone.\n");
    assert_eq!(written(&world).as_deref(), Some("Half"));

    edit(&mut world, 4, &longer);
    finish_the_half_written(&mut world, &kept, 33);
}

/// The daemon tells an open plan of its block edits without a new revision of the seed.
#[test]
fn a_comment_on_a_diagram_names_its_lines_in_the_plan_as_open_not_in_the_body_last_sent() {
    let (mut world, kept) = diagram_seed(Some(TWO_DIAGRAM_BLOCKS));
    world.gesture(|app| app.click(Target::key(diagram_button(1))));
    world.settle();
    world.gesture(|app| app.type_text("Half"));
    let added = (0..8).map(|n| {
        json!({
            "op": "insert",
            "parent_id": "",
            "index": 0,
            "block": { "id": format!("b_new{n}"), "t": "p", "c": ["A new paragraph."] },
        })
    });
    world.daemon.emit(attn_protocol::DocBlockOpsMessage {
        doc: "doc-plan".into(),
        client: "client-1".into(),
        rev: 2,
        op_id: "another-agent".into(),
        ops_json: Value::Array(added.collect()).to_string(),
        ..attn_protocol::DocBlockOpsMessage::new()
    });
    world.settle();
    finish_the_half_written(&mut world, &kept, 32);
}

/// Finishes the comment on the second diagram, below 8 paragraphs added to `TWO_DIAGRAMS`.
fn finish_the_half_written(world: &mut World, kept: &Shared, line: i64) {
    world.gesture(|app| app.type_text(" done"));
    world.gesture(|app| app.press("mod+enter"));
    pause(world);
    let saved = marks(kept);
    assert_eq!(saved.len(), 1, "{}", world.screen());
    assert_eq!(saved[0]["text"], "Half done");
    assert_eq!(saved[0]["anchor"]["start_line"], line);
    assert_eq!(ring_of(world, saved[0]["id"].as_str().unwrap()).len(), 1);
    world.advance(Duration::from_secs(5));
    assert!(world.runtime_is_at_rest());
}
