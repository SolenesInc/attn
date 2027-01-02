#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::thread;

use attn_protocol::{
    DesktopCreateMessage, DesktopDockTileMessage, LayoutDockEdge, ModuleListResult,
    ModuleSourcesEvent, ProfileActionResultMessage, ProfileCreateMessage, ProfileSelectMessage,
    SettingsUpdatedMessage, SurfaceShotResult, TileRefusal, TileRequestMessage, TileResultMessage,
};
use attn_testworld::{App, World, register_sessions};
use serde_json::{Value, json};

const SCREEN: &str = r#"{"module":"sessions","screen":"sessions"}"#;
const PICTURE: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAMAAAACCAIAAAASFvFNAAAAC0lEQVR4nGNgwAkAABoAAdpcg+MAAAAASUVORK5CYII=";

fn act(app: &App, command: &Value) -> ProfileActionResultMessage {
    let request = command["request_id"].as_str().unwrap();
    app.request(
        command,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == request,
    )
}

fn dock(
    app: &App,
    desktop: &str,
    anchor: Option<&str>,
    tile: &str,
    params: &str,
) -> ProfileActionResultMessage {
    let dock = DesktopDockTileMessage {
        desktop_id: desktop.into(),
        anchor_id: anchor.map(Into::into),
        edge: LayoutDockEdge::Right,
        tile_id: tile.into(),
        tile_kind: "module".into(),
        tile_params: Some(params.into()),
        request_id: format!("dock-{tile}-{params}"),
        ..DesktopDockTileMessage::new()
    };
    act(app, &serde_json::to_value(dock).unwrap())
}

fn another_desktop(app: &App) -> String {
    let create = DesktopCreateMessage {
        profile_id: attn_protocol::ProfileRef::new(app.selected_profile()),
        request_id: "another-desktop".into(),
        ..DesktopCreateMessage::default()
    };
    let made = act(app, &serde_json::to_value(create).unwrap());
    made.profile.unwrap().current_desktop_id
}

#[test]
fn a_shot_and_a_press_of_a_module_screen_reach_whichever_of_its_tiles_a_window_shows() {
    let mut w = World::new(&[]);
    let app = w.trusted_app();
    let cli = w.client();
    register_sessions(&w, &cli, &["s1"]);
    let (here, anchor) = app.pane("s1").expect("s1 in a pane");
    fs::create_dir_all(w.path("")).unwrap();
    let out = w.path("screen.png");
    let screen = "sessions/sessions";
    let refused = |name: &str, code: &str, said: &[&str]| {
        let refusal = cli.refusal_as("s1", "surface shot", json!({"surface": name, "to": out}));
        assert!(
            refusal.code == code && said.iter().all(|want| refusal.message.contains(want)),
            "surface shot {name}: {refusal:?}, want {code} saying {said:?}"
        );
    };

    refused("nothing/sessions", "not_found", &["nothing"]);
    refused(
        "sessions/nothing",
        "not_found",
        &["has no screen nothing", "sessions"],
    );
    refused(screen, "not_shown", &["no tile shows", "attn module open"]);

    let elsewhere = another_desktop(&app);
    for (desktop, anchor, tile) in [
        (&here, Some(anchor.as_str()), "tile-here"),
        (&elsewhere, None, "tile-elsewhere"),
    ] {
        let docked = dock(&app, desktop, anchor, tile, SCREEN);
        assert!(docked.success, "docking {tile}: {:?}", docked.error);
    }

    let answer = |shown: &str, here: TileRefusal| {
        let mut asked = Vec::new();
        while asked.len() < 2 {
            let request: TileRequestMessage = app.await_event("tile_request", |_| true);
            asked.push(request.tile_id.clone());
            let mut reply = TileResultMessage {
                request_id: request.request_id,
                ..TileResultMessage::new()
            };
            if request.tile_id != shown {
                reply.refused = Some(if request.tile_id == "tile-here" {
                    here.clone()
                } else {
                    TileRefusal::OtherDesktop
                });
                app.send(&reply);
                continue;
            }
            reply.success = true;
            reply.png =
                (request.action == attn_protocol::TileAction::Shot).then(|| PICTURE.to_string());
            app.send(&reply);
            break;
        }
        asked
    };

    for shown in ["tile-here", "tile-elsewhere"] {
        let client = w.client();
        let args = json!({"surface": screen, "to": out});
        let shot =
            thread::spawn(move || client.run_in::<SurfaceShotResult>("s1", "surface shot", args));
        answer(shown, TileRefusal::OtherDesktop);
        let taken = shot.join().unwrap();
        assert!(
            fs::read(&out).unwrap() == decoded(PICTURE) && (taken.width, taken.height) == (3, 2),
            "surface shot with {shown} shown saved {taken:?}, want the app's 3x2 picture"
        );

        let client = w.client();
        let press = thread::spawn(move || {
            let args = json!({"surface": screen, "keys": ["Down"]});
            client.run_in::<Value>("s1", "surface press", args)
        });
        answer(shown, TileRefusal::OtherDesktop);
        press.join().unwrap();
    }

    for (on_the_users_desktop, said) in [
        (
            TileRefusal::OtherDesktop,
            &[
                "the desktop the user is on",
                "Home and Desktop 2",
                "attn module open",
            ][..],
        ),
        (
            TileRefusal::WindowHidden,
            &["hidden, minimized or covered", "Try again"][..],
        ),
        (
            TileRefusal::Covered,
            &["a panel or a dialog", "Try again"][..],
        ),
    ] {
        thread::scope(|scope| {
            let shot = scope.spawn(|| refused(screen, "not_shown", said));
            let asked = answer("", on_the_users_desktop);
            assert_eq!(
                asked.len(),
                2,
                "with no tile shown the app was asked {asked:?}"
            );
            shot.join().unwrap();
        });
    }
}

fn decoded(picture: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(picture)
        .unwrap()
}

#[test]
fn a_module_screen_opens_in_a_tile_and_each_profile_picks_its_own_sidebar_shelf_and_dialog_screen()
{
    let mut w = World::new(&[]);
    let app = w.app();
    register_sessions(&w, &w.client(), &["s1"]);
    let (desktop, anchor) = app.pane("s1").expect("s1 in a pane");

    let refused = dock(
        &app,
        &desktop,
        Some(&anchor),
        "tile-sessions",
        r#"{"module":"sessions"}"#,
    );
    assert!(
        !refused.success
            && refused
                .error
                .as_deref()
                .is_some_and(|e| e.contains("<module>/<screen>")),
        "a module tile with no screen: {refused:?}"
    );
    let docked = dock(&app, &desktop, Some(&anchor), "tile-sessions", SCREEN);
    assert!(docked.success, "{:?}", docked.error);
    let shown = w.app();
    let mut desktops = shown.initial.desktops.iter().flatten();
    let here = desktops.find(|d| d.id == desktop).expect("the desktop");
    let tree: Value = serde_json::from_str(&here.tree_json).unwrap();
    let tile = tile_of(&tree, "tile-sessions").expect("the docked tile");
    assert_eq!(
        (&tile["tile_kind"], &tile["tile_params"]),
        (&json!("module"), &json!(SCREEN))
    );

    let create = ProfileCreateMessage {
        name: "Other".into(),
        request_id: "make-other".into(),
        ..ProfileCreateMessage::new()
    };
    let other = act(&app, &serde_json::to_value(create).unwrap())
        .profile
        .unwrap()
        .id;
    let other_app = w.app();
    let select = ProfileSelectMessage {
        profile_id: other,
        request_id: "select-other".into(),
        ..ProfileSelectMessage::new()
    };
    act(&other_app, &serde_json::to_value(select).unwrap());

    for key in ["sidebar.screen", "shelf.screen", "dialog.screen"] {
        let refused = app.try_set(key, "sessions");
        assert!(
            refused.success != Some(true)
                && refused
                    .error
                    .as_deref()
                    .is_some_and(|e| e.contains("<module>/<screen>")),
            "{key} = sessions: {refused:?}"
        );
        let picked = |peer: &App, value: &str| {
            peer.set(key, value);
            let mine = told(&app, key, key);
            let theirs = told(&other_app, key, key);
            if std::ptr::eq(peer, &app) {
                mine
            } else {
                theirs
            }
        };
        assert_eq!(picked(&app, "sessions/sessions"), "sessions/sessions");
        assert_eq!(picked(&other_app, "sessions/home"), "sessions/home");
        assert_eq!(picked(&other_app, ""), "", "attn's own is back");
        app.set("queue_mode_enabled", "true");
        assert_eq!(
            told(&app, "queue_mode_enabled", key),
            "sessions/sessions",
            "the first profile keeps its pick"
        );
        told(&other_app, "queue_mode_enabled", key);
        assert_eq!(picked(&app, ""), "", "attn's own is back");
        app.set("queue_mode_enabled", "false");
        told(&app, "queue_mode_enabled", key);
        told(&other_app, "queue_mode_enabled", key);
    }
}

fn told(app: &App, changed: &str, key: &str) -> String {
    let update: SettingsUpdatedMessage =
        app.await_event("settings_updated", |m: &SettingsUpdatedMessage| {
            m.request_id.is_none() && m.changed_key.as_deref() == Some(changed)
        });
    let update = serde_json::to_value(update).unwrap();
    update["settings"][key].as_str().unwrap_or_default().into()
}

fn tile_of<'a>(node: &'a Value, tile: &str) -> Option<&'a Value> {
    match node {
        Value::Object(fields) if fields.get("tile_id").and_then(Value::as_str) == Some(tile) => {
            Some(node)
        }
        Value::Object(fields) => fields.values().find_map(|child| tile_of(child, tile)),
        Value::Array(children) => children.iter().find_map(|child| tile_of(child, tile)),
        _ => None,
    }
}

#[test]
fn the_attn_pull_requests_and_dialogs_modules_are_built_in() {
    let mut w = World::new(&[]);
    let app = w.app();
    let sources: ModuleSourcesEvent = app.await_event("module_sources", |_| true);
    for (module, title, screen) in [
        ("about", "attn", "attn"),
        ("pull-requests", "Pull requests", "pull-requests"),
        ("dialogs", "Dialogs", "dialog"),
    ] {
        let loaded = sources
            .modules
            .iter()
            .find(|m| m.module == module && m.version == 0);
        let loaded = loaded.unwrap_or_else(|| panic!("the app was not sent {module}"));
        let screens: Vec<_> = loaded.screens.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            (loaded.built_in, loaded.title.as_str(), screens),
            (Some(true), title, vec![screen]),
            "{module}"
        );
        let listed: ModuleListResult = w.client().run("module ls", json!({}));
        assert!(
            listed.modules.iter().any(|m| m.name == module),
            "{module} is not listed"
        );
    }

    let trusted = w.trusted_app();
    let open = json!({
        "cmd": "file_open",
        "request_id": "logo",
        "address": {"module_file": {"module": "about", "path": "logo.png"}},
    });
    let logo: Value = trusted.request(&open, "file_open_result", |r: &Value| {
        r["request_id"] == "logo"
    });
    assert_eq!(logo["file"]["media_type"], "image/png", "{logo}");

    app.set("whats_new.dismissed", "2026-12");
    let now = serde_json::to_value(w.app().initial.as_ref()).unwrap();
    assert_eq!(now["settings"]["whats_new.dismissed"], "2026-12");
}
