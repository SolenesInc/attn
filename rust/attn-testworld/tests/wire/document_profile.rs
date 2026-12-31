#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::os::unix::fs::symlink;
use std::thread;

use attn_protocol::{
    OpenMarkdownMessage, OpenMarkdownResultMessage, ProfileActionResultMessage,
    ProfileCreateMessage, ProfileID, ProfileSelectMessage, Session, TileDocumentReadMessage,
    TileDocumentReadResultMessage,
};
use attn_testworld::{App, World};
use serde_json::json;
use uuid::Uuid;

fn read_doc(app: &App, profile_id: &str, path: &str) -> TileDocumentReadResultMessage {
    let req = TileDocumentReadMessage {
        profile_id: ProfileID::new(profile_id),
        path: path.into(),
        request_id: Some(Uuid::new_v4().to_string()),
        ..TileDocumentReadMessage::new()
    };
    app.request(
        &req,
        "tile_document_read_result",
        |r: &TileDocumentReadResultMessage| r.request_id == req.request_id,
    )
}

#[test]
fn the_documents_a_profile_keeps_in_attns_data_folder_open_in_that_profile_alone() {
    let mut w = World::new(&[]);
    let keel_home = w.data().join("crew").join("keel");
    fs::create_dir_all(keel_home.join("handoffs")).unwrap();
    let charter_path = keel_home.join("CHARTER.md");
    let charter_text = "# keel\n\nWhat I care about.\n";
    fs::write(&charter_path, charter_text).unwrap();
    fs::write(
        keel_home.join("handoffs").join("2026-01-01-0000.md"),
        "Where I left off.\n",
    )
    .unwrap();
    w.restart();

    let app = w.trusted_app();
    let home_profile = app.selected_profile();

    let create_profile = ProfileCreateMessage {
        name: "Other".into(),
        request_id: Uuid::new_v4().to_string(),
        ..ProfileCreateMessage::new()
    };
    let made = app.request(
        &create_profile,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == create_profile.request_id,
    );
    let other_id = made.profile.expect("other profile").id;

    let other_app = w.trusted_app();
    let select = ProfileSelectMessage {
        profile_id: other_id.clone(),
        request_id: Uuid::new_v4().to_string(),
        ..ProfileSelectMessage::new()
    };
    let selected = other_app.request(
        &select,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == select.request_id,
    );
    assert!(selected.success, "{selected:?}");

    let charter = charter_path.to_str().unwrap();
    let read = read_doc(&app, &home_profile, charter);
    assert!(read.success, "{read:?}");
    assert_eq!(read.content.as_deref(), Some(charter_text));

    let open_req = OpenMarkdownMessage {
        path: charter.into(),
        request_id: Some(Uuid::new_v4().to_string()),
        ..OpenMarkdownMessage::new()
    };
    let opened = app.request(
        &open_req,
        "open_markdown_result",
        |r: &OpenMarkdownResultMessage| r.request_id == open_req.request_id,
    );
    assert!(opened.success, "{opened:?}");

    let denied = read_doc(&other_app, other_id.as_str(), charter);
    assert!(!denied.success, "{denied:?}");
    assert!(
        denied
            .error
            .as_deref()
            .is_some_and(|err| err.contains("data folder")),
        "{denied:?}"
    );

    let legacy_module_readme = w
        .data()
        .join("modules")
        .join(&home_profile)
        .join("notes")
        .join("README.md");
    fs::create_dir_all(legacy_module_readme.parent().unwrap()).unwrap();
    fs::write(&legacy_module_readme, "# legacy\n").unwrap();
    let refused_legacy = read_doc(&app, &home_profile, legacy_module_readme.to_str().unwrap());
    assert!(!refused_legacy.success, "{refused_legacy:?}");
    assert!(
        refused_legacy
            .error
            .as_deref()
            .is_some_and(|err| err.contains("data folder")),
        "{refused_legacy:?}"
    );

    let kept = w.data().join("kept.md");
    fs::write(&kept, "# kept\n").unwrap();
    let linked = keel_home.join("linked.md");
    symlink(&kept, &linked).unwrap();
    let refused_link = read_doc(&app, &home_profile, linked.to_str().unwrap());
    assert!(!refused_link.success, "{refused_link:?}");
}

#[test]
fn remote_tile_document_missing_errors_classify_by_not_found_alone() {
    let mut home = World::new(&[]);
    let outpost = World::new(&[]);
    let app = home.trusted_app();
    let paired = home.pair_outpost(&app, "studio", &outpost);
    let profile_id = app.selected_profile();

    let shop = outpost.path("shop");
    fs::create_dir_all(&shop).unwrap();

    let cli = home.client();
    cli.inject_session(Session {
        id: attn_protocol::SessionID::new("s-outpost"),
        label: "s-outpost".into(),
        directory: shop.to_str().unwrap().into(),
        agent: "claude".into(),
        state: attn_protocol::SessionState::Idle,
        host: Some(paired.id.clone()),
        profile_id: ProfileID::new(profile_id),
        ..Session::default()
    });

    let absent = shop.join("absent.md");
    let refused_absent = cli.refusal_as(
        "s-outpost",
        "doc read",
        json!({"path": absent.to_str().unwrap()}),
    );
    assert_eq!(refused_absent.code, "not_found", "{refused_absent:?}");

    let raced = shop.join("raced.md");
    fs::write(&raced, "# raced\n").unwrap();
    let stat_done = outpost.pause_at("tile-document-read-stat-done");
    let raced_arg = raced.to_str().unwrap().to_owned();
    let cli_for_race = home.client();
    let reader = thread::spawn(move || {
        cli_for_race.refusal_as("s-outpost", "doc read", json!({"path": raced_arg}))
    });
    let held = stat_done.held();
    fs::remove_file(&raced).unwrap();
    held.release();
    let refused_raced = reader.join().unwrap();
    assert_eq!(refused_raced.code, "not_found", "{refused_raced:?}");

    let refused_path = outpost.data().join("file not found: secret.md");
    fs::write(&refused_path, "# secret\n").unwrap();
    let refused_data = cli.refusal_as(
        "s-outpost",
        "doc read",
        json!({"path": refused_path.to_str().unwrap()}),
    );
    assert_ne!(refused_data.code, "not_found", "{refused_data:?}");
    assert!(
        refused_data.message.contains("data folder"),
        "{refused_data:?}"
    );

    let folder = shop.join("folder.md");
    fs::create_dir_all(&folder).unwrap();
    let refused_dir = cli.refusal_as(
        "s-outpost",
        "doc read",
        json!({"path": folder.to_str().unwrap()}),
    );
    assert_ne!(refused_dir.code, "not_found", "{refused_dir:?}");
    assert!(
        refused_dir.message.contains("not a regular file"),
        "{refused_dir:?}"
    );

    let huge = shop.join("too-large.md");
    fs::write(&huge, vec![b'a'; (1 << 20) + 16]).unwrap();
    let refused_huge = cli.refusal_as(
        "s-outpost",
        "doc read",
        json!({"path": huge.to_str().unwrap()}),
    );
    assert_ne!(refused_huge.code, "not_found", "{refused_huge:?}");
    assert!(
        refused_huge.message.contains("too large"),
        "{refused_huge:?}"
    );

    let open_missing = OpenMarkdownMessage {
        host: Some(paired.id.clone()),
        path: absent.to_str().unwrap().into(),
        request_id: Some(Uuid::new_v4().to_string()),
        ..OpenMarkdownMessage::new()
    };
    let opened = app.request(
        &open_missing,
        "open_markdown_result",
        |r: &OpenMarkdownResultMessage| r.request_id == open_missing.request_id,
    );
    assert!(!opened.success, "{opened:?}");

    let read_req = TileDocumentReadMessage {
        host: Some(paired.id),
        profile_id: ProfileID::new(app.selected_profile()),
        path: absent.to_str().unwrap().into(),
        request_id: Some(Uuid::new_v4().to_string()),
        ..TileDocumentReadMessage::new()
    };
    let read_missing = app.request(
        &read_req,
        "tile_document_read_result",
        |r: &TileDocumentReadResultMessage| r.request_id == read_req.request_id,
    );
    assert!(!read_missing.success, "{read_missing:?}");

    let open_err = opened.error.as_deref().unwrap_or_default();
    let read_err = read_missing.error.as_deref().unwrap_or_default();
    assert!(
        open_err.starts_with("studio: ") && read_err.starts_with("studio: "),
        "open_markdown error={open_err:?}, tile_document_read error={read_err:?}"
    );
}
