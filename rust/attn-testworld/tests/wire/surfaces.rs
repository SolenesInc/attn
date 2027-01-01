#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;

use attn_protocol::{
    ProfileActionResultMessage, ProfileArrangementChangedMessage, ProfileCreateMessage, ProfileID,
    ProfileSelectMessage, RunCommandMessage, SurfaceListResult, SurfaceOpenResult,
};
use attn_testworld::{App, World, register_sessions};
use serde_json::{Value, json};

const CLOUD_MESSAGE_BYTES: usize = (64 << 10) - 6 - 16;

fn surface_file(w: &World, name: &str, content: &str) -> std::path::PathBuf {
    let folder = w.path("docs");
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join(name);
    fs::write(&file, content).unwrap();
    file
}

fn open(w: &World, file: &Path, id: Option<&str>) -> SurfaceOpenResult {
    let mut args = json!({"path": file});
    if let Some(id) = id {
        args["id"] = json!(id);
    }
    w.client().run_in("s1", "surface open", args)
}

#[test]
fn a_phone_gets_a_long_surface_whole_and_only_the_size_of_one_that_is_too_large() {
    let mut w = World::with_cloud(&[]);
    let app = w.app();
    register_sessions(&w, &w.client(), &["s1"]);
    app.set("asks_enabled", "true");
    let phone = w.phone(&app);
    let opens = |surface: &str| {
        phone.send(&json!({"cmd": "surface_open", "surface": surface}));
        phone.await_event("surface_changed", |v| v["surface"] == surface)
    };

    let many_frames = "a".repeat(5 * CLOUD_MESSAGE_BYTES);
    let content = json!({"title": "Long", "nodes": [
        {"id": "box", "k": "col", "c": [{"id": "t", "k": "text", "p": {"text": many_frames}}]}
    ]});
    let long = open(
        &w,
        &surface_file(&w, "long.json", &content.to_string()),
        None,
    );
    let whole = opens(&long.surface);
    let text = whole["nodes"]["t"]["p"]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(
        text == many_frames && whole["too_large_bytes"].is_null(),
        "a surface of several frames came with {} bytes of its text, too_large_bytes {}",
        text.len(),
        whole["too_large_bytes"]
    );

    let line = 512 << 10;
    let mut script = UnixStream::connect(w.data().join("attn.sock")).unwrap();
    let mut heard = BufReader::new(script.try_clone().unwrap());
    let mut hears = || {
        let mut said = String::new();
        heard.read_line(&mut said).unwrap();
        said
    };
    let start = json!({"cmd": "surface_stream", "profile_id": app.selected_profile(), "title": "Live", "session_id": "s1"});
    writeln!(script, "{start}").unwrap();
    let ack: Value = serde_json::from_str(&hears()).unwrap();
    assert_eq!(ack["ok"], true, "{ack}");
    writeln!(
        script,
        r#"{{"nodes":[{{"id":"t","k":"text","p":{{"text":""}}}}]}}"#
    )
    .unwrap();
    let appended = json!({"ops": [["text", "t", "append", "a".repeat(line)]]});
    for _ in 0..9 {
        writeln!(script, "{appended}").unwrap();
    }
    writeln!(script, r#"{{"hello":1}}"#).unwrap();
    hears();

    let large = opens(ack["surface"].as_str().unwrap());
    assert!(
        large["too_large_bytes"].as_u64().unwrap_or_default() > 9 * line as u64
            && large["nodes"].is_null()
            && large["closed"].is_null(),
        "a surface too large to send = {large}"
    );
}

#[test]
fn a_surface_of_one_profile_is_not_shown_in_another() {
    let mut w = World::new(&[]);
    let app = w.app();
    let cli = w.client();
    register_sessions(&w, &cli, &["s1"]);
    let file = surface_file(
        &w,
        "one.json",
        r#"{"nodes":[{"id":"t","k":"text","p":{"text":"hi"}}]}"#,
    );
    let opened = open(&w, &file, None);
    app.await_event(
        "profile_arrangement_changed",
        |m: &ProfileArrangementChangedMessage| {
            m.desktops.iter().any(|desktop| {
                desktop.id == opened.desktop_id
                    && holds_surface(
                        &serde_json::from_str(&desktop.tree_json).unwrap_or_default(),
                        &opened.tile_id,
                    )
            })
        },
    );

    let create = ProfileCreateMessage {
        name: "other".into(),
        request_id: "make-other".into(),
        ..ProfileCreateMessage::new()
    };
    let made: ProfileActionResultMessage = app.request(
        &create,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == "make-other",
    );
    let other = made.profile.expect("the other profile").id;
    let other_app = w.app_on(other.as_str());

    let read = cli.try_run_command::<Value>(&RunCommandMessage {
        profile_id: Some(attn_protocol::ProfileRef::new(other.as_str())),
        command: "surface read".into(),
        args: Some(serde_json::from_value(json!({"surface": opened.surface})).unwrap()),
        ..RunCommandMessage::new()
    });
    assert!(read.is_err(), "another profile read the surface: {read:?}");
    let listed: SurfaceListResult = cli.run_in_profile(other.as_str(), "surface ls", json!({}));
    assert!(listed.surfaces.is_empty(), "{:?}", listed.surfaces);
    open(&w, &file, Some(&opened.surface));
    select(&other_app, &other);
    assert!(
        !other_app.was_told_of(&opened.surface),
        "surface {} reached the other profile's app",
        opened.surface
    );
}

fn select(app: &App, profile: &ProfileID) {
    let select = ProfileSelectMessage {
        profile_id: profile.clone(),
        request_id: "select-other".into(),
        ..ProfileSelectMessage::new()
    };
    let selected: ProfileActionResultMessage = app.request(
        &select,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == "select-other",
    );
    assert!(selected.success, "{:?}", selected.error);
}

fn holds_surface(node: &Value, tile: &str) -> bool {
    match node {
        Value::Object(fields) => {
            let here = fields.get("tile_id").and_then(Value::as_str) == Some(tile)
                && fields.get("tile_kind").and_then(Value::as_str) == Some("surface");
            here || fields.values().any(|child| holds_surface(child, tile))
        }
        Value::Array(children) => children.iter().any(|child| holds_surface(child, tile)),
        _ => false,
    }
}
