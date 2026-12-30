#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::os::unix::fs::symlink;

use attn_protocol::{
    OpenMarkdownMessage, OpenMarkdownResultMessage, ProfileActionResultMessage,
    ProfileCreateMessage, ProfileSelectMessage, TileDocumentReadMessage,
    TileDocumentReadResultMessage,
};
use attn_testworld::{App, World};
use uuid::Uuid;

fn read_doc(app: &App, profile_id: &str, path: &str) -> TileDocumentReadResultMessage {
    let req = TileDocumentReadMessage {
        profile_id: profile_id.into(),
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

    let denied = read_doc(&other_app, &other_id, charter);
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
