#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::path::{Path, PathBuf};

use attn_protocol::{
    DocBlockOpMessage, DocBlockOpenMessage, DocBlockOpsMessage, DocBlockRefusedMessage,
    DocBlockSnapshotMessage, DocConvertMessage, OpenMarkdownMessage, OpenMarkdownResultMessage,
};
use attn_testworld::{App, World, register_sessions};
use serde_json::{Value, json};

const NOTE: &str = r#"{"v":1,"blocks":[{"id":"b_01","t":"p","c":["Hello"]}]}"#;

const EDIT: &str = "typed";

#[test]
fn an_edit_of_a_note_stopped_before_its_history_is_saved_is_applied_once() {
    let mut w = World::new(&[]);
    fs::create_dir_all(notebook(&w)).unwrap();
    fs::write(notebook(&w).join("plan.attndoc"), NOTE).unwrap();
    an_edit_stopped_before_its_history_is_saved(&mut w, &note("plan.attndoc"));
}

#[test]
fn an_edit_of_a_seed_stopped_before_its_history_is_saved_is_applied_once() {
    let mut w = World::new(&[]);
    let planted = json!({"title": "Add a discount field", "body": "Hello"});
    let planted: Value = w.client().run("seed plant", planted);
    let seed = planted["id"].as_str().unwrap();
    let body = DocBlockOpenMessage {
        path: format!("seed:{seed}"),
        seed_id: Some(seed.into()),
        ..DocBlockOpenMessage::new()
    };
    an_edit_stopped_before_its_history_is_saved(&mut w, &body);
}

fn an_edit_stopped_before_its_history_is_saved(w: &mut World, document: &DocBlockOpenMessage) {
    let before = stop_an_edit(w, document);
    w.start();
    let app = w.app();
    let after = open_after(&app, document, &before);
    let again = type_world(&app, &after);
    assert_typed_once(&app, document);
    assert_eq!(after.pending_op_applied, Some(true));
    let missed = after.since_ops.as_deref().unwrap_or_default();
    let missed: Vec<_> = missed.iter().map(|op| op.op_id.as_str()).collect();
    assert_eq!(
        missed,
        [EDIT],
        "the edits since the revision before the stop"
    );
    assert_eq!(after.rev, before.rev.map(|rev| rev + 1));
    assert_eq!(Some(again.rev), after.rev, "the edit sent once more");
}

#[test]
fn a_failed_sidecar_save_on_reload_does_not_advance_the_documents_revision() {
    const GOODBYE: &str = r#"{"v":1,"blocks":[{"id":"b_01","t":"p","c":["Goodbye"]}]}"#;

    let mut w = World::new(&[]);
    fs::create_dir_all(notebook(&w)).unwrap();
    let file = notebook(&w).join("plan.attndoc");
    fs::write(&file, NOTE).unwrap();
    let app = w.app();
    let before = open(&app, &note("plan.attndoc"));
    assert_eq!(before.rev, Some(0));

    let refused = w.refuse("database-commits");
    fs::write(&file, GOODBYE).unwrap();
    let failed: DocBlockSnapshotMessage =
        app.request(&note("plan.attndoc"), "doc_block_snapshot", |_| true);
    assert!(
        !failed.success,
        "expected sidecar save failure to propagate"
    );
    assert!(failed.error.is_some(), "expected error message on failure");
    refused.lift();

    let stale: DocBlockRefusedMessage =
        app.request(&typing(&before), "doc_block_refused", |_| true);
    assert!(
        stale.error.contains("changed on disk"),
        "stale client op must be refused, got: {}",
        stale.error
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), GOODBYE);

    let recovered = open(&app, &note("plan.attndoc"));
    assert_eq!(
        recovered.rev,
        Some(1),
        "rev must advance from 0 to 1 after recovery, not stay stuck or skip to 2"
    );
    assert!(
        recovered
            .doc_json
            .as_deref()
            .unwrap_or_default()
            .contains("Goodbye"),
        "{:?}",
        recovered.doc_json
    );

    w.restart();
    let app = w.app();
    let reopened = open(&app, &note("plan.attndoc"));
    assert_eq!(reopened.rev, Some(1));
    assert!(
        reopened
            .doc_json
            .as_deref()
            .unwrap_or_default()
            .contains("Goodbye"),
        "{:?}",
        reopened.doc_json
    );
}

#[test]
fn an_edit_that_a_stop_kept_from_its_file_is_applied_when_it_is_sent_again() {
    let mut w = World::new(&[]);
    fs::create_dir_all(notebook(&w)).unwrap();
    let file = notebook(&w).join("plan.attndoc");
    fs::write(&file, NOTE).unwrap();
    let before = stop_an_edit(&mut w, &note("plan.attndoc"));
    fs::write(&file, NOTE).unwrap();
    w.start();
    let app = w.app();
    let after = open_after(&app, &note("plan.attndoc"), &before);
    assert_eq!(
        (after.pending_op_applied, after.rev),
        (Some(false), before.rev)
    );
    type_world(&app, &after);
    assert_typed_once(&app, &note("plan.attndoc"));
}

fn stop_an_edit(w: &mut World, document: &DocBlockOpenMessage) -> DocBlockSnapshotMessage {
    w.restart_crashing_at("doc-block-written");
    let app = w.app();
    let before = open(&app, document);
    app.send(&typing(&before));
    w.await_crash();
    before
}

fn open_after(
    app: &App,
    document: &DocBlockOpenMessage,
    before: &DocBlockSnapshotMessage,
) -> DocBlockSnapshotMessage {
    let reopen = DocBlockOpenMessage {
        since_rev: before.rev,
        pending_op_id: Some(EDIT.into()),
        ..document.clone()
    };
    open(app, &reopen)
}

fn assert_typed_once(app: &App, document: &DocBlockOpenMessage) {
    let shown = open(app, document).doc_json.unwrap();
    assert_eq!(shown.matches(" world").count(), 1, "{shown}");
}

#[test]
fn a_conversion_stopped_before_its_first_write_leaves_the_document_as_it_was() {
    let mut w = stop_a_conversion("doc-conversion-saved", "plan.attndoc", "plan.md");
    let app = start_again(&mut w);
    let [old, new] = files(&w, "plan.attndoc", "plan.md");
    assert_eq!((old.exists(), new.exists()), (true, false));
    assert_tile_shows(&app, &old, &new);
    assert_eq!(open(&app, &note("plan.attndoc")).rev, Some(1));
}

#[test]
fn a_conversion_stopped_before_the_old_file_is_removed_is_finished_by_the_next_start() {
    let mut w = stop_a_conversion("doc-conversion-written", "plan.attndoc", "plan.md");
    let app = start_again(&mut w);
    let [old, new] = files(&w, "plan.attndoc", "plan.md");
    assert_eq!((old.exists(), new.exists()), (false, true));
    assert_tile_shows(&app, &new, &old);
    fs::write(&old, NOTE).unwrap();
    let anew = open(&app, &note("plan.attndoc"));
    assert_eq!(anew.rev, Some(0), "a new file's revision");
}

#[test]
fn a_conversion_stopped_after_the_old_file_is_removed_is_finished_by_the_next_start() {
    let mut w = stop_a_conversion("doc-conversion-replaced", "plan.md", "plan.attndoc");
    let app = start_again(&mut w);
    let [old, new] = files(&w, "plan.md", "plan.attndoc");
    assert_eq!((old.exists(), new.exists()), (false, true));
    assert_tile_shows(&app, &new, &old);
}

#[test]
fn a_stopped_conversion_keeps_an_old_file_that_was_changed_since() {
    let mut w = stop_a_conversion("doc-conversion-written", "plan.md", "plan.attndoc");
    let [old, new] = files(&w, "plan.md", "plan.attndoc");
    fs::write(&old, "Hello again\n").unwrap();
    let app = start_again(&mut w);
    assert_eq!(fs::read_to_string(&old).unwrap(), "Hello again\n");
    assert!(new.exists());
    assert_tile_shows(&app, &old, &new);
}

fn stop_a_conversion(point: &str, from: &str, to: &str) -> World {
    let mut w = World::new(&[]);
    let app = w.app();
    show_in_a_tile(&w, &app, &notebook(&w).join(from));
    w.restart_crashing_at(point);
    let app = w.app();
    if from.ends_with(".attndoc") {
        type_world(&app, &open(&app, &note(from)));
    }
    app.send(&conversion(from, to));
    w.await_crash();
    w
}

fn start_again(w: &mut World) -> App {
    w.start();
    w.settle();
    w.app()
}

fn files(w: &World, from: &str, to: &str) -> [PathBuf; 2] {
    [from, to].map(|name| notebook(w).join(name))
}

fn assert_tile_shows(app: &App, shown: &Path, other: &Path) {
    let desktops = app.initial.desktops.iter().flatten();
    let tiles: String = desktops.map(|desktop| desktop.tree_json.as_str()).collect();
    assert!(tiles.contains(shown.to_str().unwrap()), "{tiles}");
    assert!(!tiles.contains(other.to_str().unwrap()), "{tiles}");
}

fn notebook(w: &World) -> PathBuf {
    w.data().join("notebook")
}

fn note(name: &str) -> DocBlockOpenMessage {
    DocBlockOpenMessage {
        path: name.into(),
        ..DocBlockOpenMessage::new()
    }
}

fn open(app: &App, document: &DocBlockOpenMessage) -> DocBlockSnapshotMessage {
    let opened: DocBlockSnapshotMessage = app.request(document, "doc_block_snapshot", |_| true);
    assert!(opened.success, "{:?}", opened.error);
    opened
}

fn typing(opened: &DocBlockSnapshotMessage) -> DocBlockOpMessage {
    let blocks: Value = serde_json::from_str(opened.doc_json.as_ref().unwrap()).unwrap();
    let block = &blocks["blocks"][0]["id"];
    let splice = json!([{"op": "splice", "block_id": block, "at": 5, "ins": " world"}]);
    DocBlockOpMessage {
        doc: opened.doc.clone().unwrap(),
        client: opened.client.clone().unwrap(),
        op_id: EDIT.into(),
        base_rev: opened.rev.unwrap(),
        ops_json: splice.to_string(),
        ..DocBlockOpMessage::new()
    }
}

fn type_world(app: &App, opened: &DocBlockSnapshotMessage) -> DocBlockOpsMessage {
    app.request(
        &typing(opened),
        "doc_block_ops",
        |ops: &DocBlockOpsMessage| ops.op_id == EDIT,
    )
}

fn conversion(from: &str, to: &str) -> DocConvertMessage {
    let target = if to.ends_with(".md") {
        attn_protocol::DocConvertTarget::Markdown
    } else {
        attn_protocol::DocConvertTarget::Attndoc
    };
    DocConvertMessage {
        request_id: "convert".into(),
        path: from.into(),
        target,
        ..DocConvertMessage::new()
    }
}

fn show_in_a_tile(w: &World, app: &App, file: &Path) {
    fs::create_dir_all(notebook(w)).unwrap();
    let content = if file.ends_with("plan.md") {
        "Hello\n"
    } else {
        NOTE
    };
    fs::write(file, content).unwrap();
    register_sessions(w, &w.client(), &["s1"]);
    let show = OpenMarkdownMessage {
        path: file.to_str().unwrap().into(),
        session_id: Some(attn_protocol::SessionID::new("s1")),
        request_id: Some("show".into()),
        ..OpenMarkdownMessage::new()
    };
    let shown: OpenMarkdownResultMessage = app.request(&show, "open_markdown_result", |_| true);
    assert!(shown.success, "{:?}", shown.error);
}
