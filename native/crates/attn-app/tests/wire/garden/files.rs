use attn_protocol::{
    FsExistsResult, FsExistsResultMessage, SeedFile, SeedFileTargetResult,
    SeedFileTargetResultMessage, SeedFileTransferResult, SeedFileTransferResultMessage,
    SeedLinkedDocument,
};
use attn_testkit::{Request, Target, World};
use rune::FileDialogKind;
use serde_json::json;

use super::*;

const SEED: &str = "Ship the report";
const AT: &str = "2026-08-29T20:00:00Z";

fn kept(filename: &str, size: i64) -> SeedFile {
    SeedFile {
        filename: filename.into(),
        relative_target: filename.into(),
        size,
        modified_at: AT.into(),
    }
}

fn linked(kind: &str, f: impl FnOnce(&mut SeedLinkedDocument)) -> SeedLinkedDocument {
    let mut reference = SeedLinkedDocument {
        kind: kind.into(),
        ..SeedLinkedDocument::default()
    };
    f(&mut reference);
    reference
}

fn file(path: &str) -> SeedLinkedDocument {
    linked("markdown_file", |r| r.path = Some(path.into()))
}

/// The garden open on a seed that keeps `files` and links to `references`, over a daemon
/// that says each path in `missing` is not on disk and refuses every transfer with `refusal`.
fn opened(
    files: Vec<SeedFile>,
    references: Vec<SeedLinkedDocument>,
    missing: &'static [&'static str],
    refusal: Option<&'static str>,
) -> World {
    opened_on(|daemon| daemon, files, references, missing, refusal)
}

/// As `opened`, over the daemon `on` makes of the garden's.
fn opened_on(
    on: impl FnOnce(attn_testkit::Daemon) -> attn_testkit::Daemon,
    files: Vec<SeedFile>,
    references: Vec<SeedLinkedDocument>,
    missing: &'static [&'static str],
    refusal: Option<&'static str>,
) -> World {
    let held = seed("s-ship11", SEED);
    let daemon = on(daemon(vec![held.clone()], Vec::new()));
    daemon.on("seed_document_get", move |r: &Request| {
        message(SeedDocumentGetResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            document: Some(SeedDocument {
                seed: held.clone(),
                files: files.clone(),
                references: references.clone(),
                ..SeedDocument::default()
            }),
            ..SeedDocumentGetResultMessage::new()
        })
    });
    daemon.on("fs_exists", move |r: &Request| {
        let path = format!(
            "{}/{}",
            r["root"].as_str().unwrap(),
            r["path"].as_str().unwrap()
        );
        message(FsExistsResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            result: Some(FsExistsResult {
                exists: !missing.contains(&path.as_str()),
                path,
            }),
            ..FsExistsResultMessage::new()
        })
    });
    daemon.on("seed_file_target", |r: &Request| {
        let target = r["relative_target"].as_str().unwrap();
        let notebook = match r["host"].as_str() {
            Some("mac") => "/Users/me/attn-notebook",
            _ => "/notebook",
        };
        let unsynced = r["host"].is_string() && target == "draft.pdf";
        message(SeedFileTargetResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: !unsynced,
            error: unsynced.then(|| "this outpost has not prepared its copy yet".into()),
            result: (!unsynced).then(|| SeedFileTargetResult {
                relative_target: target.into(),
                path: Some(format!("{notebook}/seeds/s-ship11/{target}")),
                ..SeedFileTargetResult::default()
            }),
            ..SeedFileTargetResultMessage::new()
        })
    });
    daemon.on("seed_file_transfer", move |r: &Request| {
        message(SeedFileTransferResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: refusal.is_none(),
            error: refusal.map(str::to_owned),
            result: refusal.is_none().then(|| SeedFileTransferResult {
                operation: r["operation"].as_str().unwrap().into(),
                seed_id: "s-ship11".into(),
                ..SeedFileTransferResult::default()
            }),
            ..SeedFileTransferResultMessage::new()
        })
    });
    let mut world = open_garden_with(daemon);
    open_row(&mut world, SEED);
    world
}

fn row(world: &World, part: &str) -> Node {
    world
        .screen()
        .get(Target::key(format!("garden.{part}.row")))
}

fn press(world: &mut World, part: &str, action: &str) {
    world.gesture(|app| app.click(Target::key(format!("garden.{part}.{action}"))));
}

fn transfers(world: &World) -> Vec<Value> {
    world
        .daemon
        .sent_of("seed_file_transfer")
        .into_iter()
        .map(|mut sent| {
            let fields = sent.as_object_mut().unwrap();
            fields.remove("request_id");
            fields.remove("cmd");
            sent
        })
        .collect()
}

#[test]
fn opens_reveals_and_moves_out_a_kept_document_where_the_user_chooses_but_never_opens_a_runnable_file()
 {
    let mut world = opened(
        vec![kept("report.pdf", 1234), kept("setup.command", 12)],
        Vec::new(),
        &[],
        None,
    );

    let item = row(&world, "file.report.pdf");
    assert_eq!(
        (item.role.as_str(), item.name.as_deref()),
        ("list-item", Some("report.pdf · 1,234 bytes"))
    );
    assert!(
        world
            .screen()
            .find(Target::key("garden.file.setup.command.open"))
            .is_none()
    );

    press(&mut world, "file.report.pdf", "open");
    assert_eq!(
        world.daemon.sent_of("seed_file_target")[0]["purpose"],
        "file"
    );
    assert_eq!(
        world.opened_links(),
        vec!["file:///notebook/seeds/s-ship11/report.pdf".to_owned()]
    );

    press(&mut world, "file.report.pdf", "reveal");
    assert_eq!(
        world.revealed_paths(),
        vec!["/notebook/seeds/s-ship11/report.pdf".to_owned()]
    );
    press(&mut world, "file.setup.command", "reveal");
    assert_eq!(
        world.revealed_paths(),
        vec!["/notebook/seeds/s-ship11/setup.command".to_owned()]
    );

    press(&mut world, "file.setup.command", "move-out");
    world.answer_file_dialog(None);
    assert!(transfers(&world).is_empty());
    press(&mut world, "file.report.pdf", "move-out");
    assert_eq!(
        world.file_dialog(),
        Some((FileDialogKind::Save, "Move file out of this seed".into()))
    );
    world.answer_file_dialog(Some("/tmp/out/report.pdf"));
    assert_eq!(
        transfers(&world),
        vec![json!({
            "seed_id": "s-ship11",
            "operation": "detach",
            "filename": "report.pdf",
            "destination_path": "/tmp/out/report.pdf",
        })]
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn keeps_linked_files_listed_brings_them_in_only_when_asked_and_says_why_it_was_refused() {
    let mut world = opened(
        Vec::new(),
        vec![file("/gone/legacy.md"), file("/tmp/legacy.md")],
        &["/gone/legacy.md"],
        Some("destination already exists"),
    );

    assert_eq!(
        row(&world, "reference.0").name.as_deref(),
        Some("linked file legacy.md · /gone · not on disk")
    );
    assert!(transfers(&world).is_empty());
    press(&mut world, "reference.0", "copy-in");
    assert_eq!(
        transfers(&world),
        vec![json!({
            "seed_id": "s-ship11",
            "operation": "copy",
            "source_path": "/gone/legacy.md",
            "legacy_reference": {"kind": "markdown_file", "path": "/gone/legacy.md"},
        })]
    );

    press(&mut world, "reference.1", "move-in");
    let error = world.screen().get(Target::key("garden.reference.1.error"));
    assert_eq!(
        (error.role.as_str(), error.name.as_deref()),
        ("alert", Some("destination already exists"))
    );
    assert_eq!(
        row(&world, "reference.1").name.as_deref(),
        Some("linked file legacy.md · /tmp")
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn removes_a_link_through_a_detach_note() {
    let mut world = opened(Vec::new(), vec![file("/repo/plan.md")], &[], None);
    world.daemon.on("seed_note", |r: &Request| {
        json!({"event": "seed_note_result", "request_id": r["request_id"], "success": true})
    });

    press(&mut world, "reference.0", "remove");
    let sent = &world.daemon.sent_of("seed_note")[0];
    assert_eq!(
        (&sent["kind"], &sent["body"], &sent["document"]),
        (
            &json!("detach"),
            &json!(""),
            &json!({"kind": "markdown_file", "path": "/repo/plan.md"})
        )
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn lists_linked_files_notebook_documents_and_pages_and_opens_each_where_it_belongs() {
    let mut world = opened(
        Vec::new(),
        vec![
            file("/repo/current.md"),
            linked("notebook", |r| {
                r.notebook_document_id = Some("nb-plan-7".into())
            }),
            linked("url", |r| r.url = Some("https://example.test/pr/1".into())),
            linked("url", |r| {
                r.url = Some("https://github.com/acme/app/pull/736".into())
            }),
        ],
        &[],
        None,
    );

    let names: Vec<_> = (0..4)
        .map(|n| {
            row(&world, &format!("reference.{n}"))
                .name
                .unwrap_or_default()
        })
        .collect();
    assert_eq!(
        names,
        [
            "linked file current.md · /repo",
            "notebook nb-plan-7",
            "link example.test · /pr/1",
            "pull request #736 · acme/app"
        ]
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("garden.reference.2.open"))
            .role,
        "link"
    );

    press(&mut world, "reference.0", "open");
    assert_eq!(
        world.daemon.sent_of("open_markdown")[0]["path"],
        "/repo/current.md"
    );
    press(&mut world, "reference.3", "open");
    assert_eq!(
        world.opened_links(),
        vec!["https://github.com/acme/app/pull/736".to_owned()]
    );
    assert!(sleeps_once_its_timers_run(&mut world));
}

#[test]
fn with_the_home_on_another_machine_files_move_in_and_out_from_this_one_and_open_from_its_copy() {
    let mut world = opened_on(
        |daemon| daemon.relaying_to("mac", "oma"),
        vec![kept("report.pdf", 1234), kept("draft.pdf", 10)],
        vec![file("docs/legacy.md"), file("/srv/notes.md")],
        &[],
        None,
    );

    press(&mut world, "file.report.pdf", "open");
    press(&mut world, "file.report.pdf", "reveal");
    assert!(
        world
            .daemon
            .sent_of("seed_file_target")
            .iter()
            .all(|r| r["host"] == "mac")
    );
    assert_eq!(
        world.opened_links(),
        vec!["file:///Users/me/attn-notebook/seeds/s-ship11/report.pdf".to_owned()]
    );
    assert_eq!(
        world.revealed_paths(),
        vec!["/Users/me/attn-notebook/seeds/s-ship11/report.pdf".to_owned()]
    );
    press(&mut world, "file.draft.pdf", "open");
    assert!(world.opened_links().is_empty());
    assert_eq!(
        world
            .screen()
            .find(Target::key("notice.text"))
            .and_then(|n| n.name),
        None
    );
    assert_eq!(
        world
            .screen()
            .find(Target::key("garden.file.draft.pdf.open"))
            .and_then(|n| n.description),
        None
    );

    press(&mut world, "file.report.pdf", "move-out");
    world.answer_file_dialog(Some("/Users/me/report.pdf"));
    press(&mut world, "reference.0", "move-in");
    world.answer_file_dialog(Some("/Users/me/legacy.md"));
    press(&mut world, "reference.1", "copy-in");
    assert_eq!(
        transfers(&world),
        vec![
            json!({
                "seed_id": "s-ship11",
                "operation": "detach",
                "filename": "report.pdf",
                "destination_path": "/Users/me/report.pdf",
                "host": "mac",
            }),
            json!({
                "seed_id": "s-ship11",
                "operation": "move",
                "source_path": "/Users/me/legacy.md",
                "legacy_reference": {"kind": "markdown_file", "path": "docs/legacy.md"},
                "host": "mac",
            }),
            json!({
                "seed_id": "s-ship11",
                "operation": "copy",
                "source_path": "/srv/notes.md",
                "legacy_reference": {"kind": "markdown_file", "path": "/srv/notes.md"},
            }),
        ]
    );
    world.advance(std::time::Duration::from_secs(6));
    assert!(world.runtime_is_at_rest());
}
