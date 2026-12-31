#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;

use attn_protocol::{
    ModuleInstallResult, ModuleScreenReportMessage, ModuleScreenShown, ModuleShowResult,
    ModuleSourceEvent, ProfileActionResultMessage, ProfileCreateMessage, ProfileSelectMessage,
    ScreenProblem,
};
use attn_testworld::{App, World};
use serde_json::{Value, json};
use uuid::Uuid;

const FEED_MANIFEST: &str = r#"name  = "feed"
title = "Feed"

[screen.feed]
script = "feed.luau"
place  = "tile"
"#;

const BROKEN_HANDLER: &str = "local ui = require(\"@rune/ui\")\n\nreturn {\n\trender = function()\n\t\treturn ui.button({ label = \"Go\", onPress = function() error(\"boom\") end })\n\tend,\n}\n";
const FIXED_HANDLER: &str = "local ui = require(\"@rune/ui\")\n\nreturn {\n\trender = function()\n\t\treturn ui.button({ label = \"Go\", onPress = function() end })\n\tend,\n}\n";

fn world_with_ok_checker() -> (World, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let checker = dir.path().join("checker");
    attn_test_programs::write_program(&checker, "#!/bin/sh\nexit 0\n", 0o755);
    let w = World::with_env(&[], &[("ATTN_MODULE_CHECK_BIN", checker.to_str().unwrap())]);
    (w, dir)
}

fn report_screen(
    w: &World,
    app: &App,
    (desktop_id, tile_id): (&str, &str),
    version: i64,
    runs: bool,
    problem: Option<(&str, i64)>,
    warnings: Option<Vec<String>>,
) {
    app.send(&ModuleScreenReportMessage {
        desktop_id: desktop_id.into(),
        tile_id: tile_id.into(),
        module: "feed".into(),
        screen: "feed".into(),
        version,
        runs,
        problem: problem.map(|(text, _)| text.into()),
        line: problem.map(|(_, line)| line),
        warnings,
        ..ModuleScreenReportMessage::new()
    });
    w.settle();
}

fn feed_screen(show: ModuleShowResult) -> ModuleScreenShown {
    assert_eq!(show.screens.len(), 1, "{:?}", show.screens);
    assert_eq!(show.screens[0].name, "feed");
    show.screens.into_iter().next().unwrap()
}

fn default_desktop(app: &App) -> String {
    let selected = app.selected_profile();
    app.initial
        .profiles
        .as_ref()
        .unwrap()
        .iter()
        .find(|p| p.id.as_str() == selected)
        .unwrap()
        .current_desktop_id
        .clone()
}

#[test]
fn modules_show_whether_an_app_shows_each_screen_and_list_its_problems() {
    let (mut w, _guard) = world_with_ok_checker();
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");
    let desktop = default_desktop(&app);

    let folder = w.write_folder(
        "feed",
        &[
            ("module.toml", FEED_MANIFEST),
            ("feed.luau", BROKEN_HANDLER),
        ],
    );
    let installed: ModuleInstallResult = cli.run("module install", json!({"source": folder}));
    assert_eq!(installed.version, 1);
    app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "feed" && event.version == 1
    });

    let failed = "runtime error: feed.luau:5: boom";
    let read = |shown: bool, problems: Vec<ScreenProblem>| {
        let raw: Value = cli.run("module show", json!({"module": "feed"}));
        let screen_json = &raw["screens"][0];
        if let Some(arr) = screen_json["problems"].as_array() {
            for item in arr {
                assert!(
                    item.get("fix").is_none(),
                    "ScreenProblem must have no fix field: {item}"
                );
            }
        }
        let show: ModuleShowResult = serde_json::from_value(raw).unwrap();
        let got = feed_screen(show);
        assert_eq!(got.shown, shown);
        let got_pairs: Vec<(i64, &str)> = got
            .problems
            .iter()
            .map(|p| (p.line, p.text.as_str()))
            .collect();
        let want_pairs: Vec<(i64, &str)> =
            problems.iter().map(|p| (p.line, p.text.as_str())).collect();
        assert_eq!(got_pairs, want_pairs);
    };

    read(false, vec![]);
    report_screen(&w, &app, (&desktop, "tile-1"), 1, true, None, None);
    read(true, vec![]);
    report_screen(
        &w,
        &app,
        (&desktop, "tile-1"),
        1,
        true,
        Some((failed, 5)),
        None,
    );
    read(
        true,
        vec![ScreenProblem {
            line: 5,
            text: failed.into(),
        }],
    );

    fs::write(folder.join("feed.luau"), FIXED_HANDLER).unwrap();
    let installed2: ModuleInstallResult = cli.run("module reload", json!({"module": "feed"}));
    assert_eq!(installed2.version, 2);
    app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "feed" && event.version == 2
    });
    read(false, vec![]);
    report_screen(&w, &app, (&desktop, "tile-1"), 2, true, None, None);
    read(true, vec![]);

    report_screen(&w, &app, (&desktop, "tile-1"), 2, false, None, None);
    read(false, vec![]);

    report_screen(
        &w,
        &app,
        (&desktop, "tile-1"),
        2,
        true,
        Some((failed, 5)),
        None,
    );
    app.close();
    w.settle();
    let show: ModuleShowResult = cli.run("module show", json!({"module": "feed"}));
    let got = feed_screen(show);
    assert!(!got.shown);
    assert!(got.problems.is_empty());
}

#[test]
fn modules_show_each_warning_of_the_running_version_once() {
    let (mut w, _guard) = world_with_ok_checker();
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");
    let desktop = default_desktop(&app);

    let folder = w.write_folder(
        "feed",
        &[
            ("module.toml", FEED_MANIFEST),
            (
                "feed.luau",
                "local ui = require(\"@rune/ui\")\nreturn { render = function() return ui.text(\"one\") end }\n",
            ),
        ],
    );
    let _: ModuleInstallResult = cli.run("module install", json!({"source": folder}));
    app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "feed" && event.version == 1
    });

    let read = |want: &[&str]| {
        let got = feed_screen(cli.run("module show", json!({"module": "feed"})));
        assert!(got.problems.is_empty(), "{:?}", got.problems);
        let want: Vec<String> = want.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(got.warnings, want);
    };

    report_screen(
        &w,
        &app,
        (&desktop, "tile-1"),
        1,
        true,
        None,
        Some(vec!["unknown colour nosuch".into()]),
    );
    report_screen(
        &w,
        &app,
        (&desktop, "tile-2"),
        1,
        true,
        None,
        Some(vec![
            "unknown colour other".into(),
            "unknown colour nosuch".into(),
        ]),
    );
    read(&["unknown colour nosuch", "unknown colour other"]);

    fs::write(
        folder.join("feed.luau"),
        "local ui = require(\"@rune/ui\")\nreturn { render = function() return ui.text(\"two\") end }\n",
    )
    .unwrap();
    let _: ModuleInstallResult = cli.run("module reload", json!({"module": "feed"}));
    app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "feed" && event.version == 2
    });
    read(&[]);

    report_screen(&w, &app, (&desktop, "tile-1"), 2, true, None, None);
    report_screen(&w, &app, (&desktop, "tile-2"), 2, true, None, None);
    read(&[]);

    report_screen(
        &w,
        &app,
        (&desktop, "tile-1"),
        2,
        true,
        None,
        Some(vec!["unknown colour nosuch".into()]),
    );
    app.close();
    w.settle();
    let got = feed_screen(cli.run("module show", json!({"module": "feed"})));
    assert!(got.warnings.is_empty(), "{:?}", got.warnings);
}

#[test]
fn modules_refuse_a_screen_report_for_a_module_of_another_profile() {
    let (mut w, _guard) = world_with_ok_checker();
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");
    let first_desktop = default_desktop(&app);

    let req = ProfileCreateMessage {
        name: "Other".into(),
        request_id: Uuid::new_v4().to_string(),
        ..ProfileCreateMessage::new()
    };
    let made = app.request(
        &req,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == req.request_id,
    );
    let other_profile = made.profile.expect("other profile");
    let other_id = other_profile.id.clone();
    let other_desktop = other_profile.current_desktop_id.clone();

    let folder = w.write_folder(
        "other-feed",
        &[
            ("module.toml", FEED_MANIFEST),
            ("feed.luau", BROKEN_HANDLER),
        ],
    );
    let _: ModuleInstallResult = cli.run_in_profile(
        other_id.as_str(),
        "module install",
        json!({"source": folder}),
    );

    let shown_in_other = || {
        let show: ModuleShowResult =
            cli.run_in_profile(other_id.as_str(), "module show", json!({"module": "feed"}));
        feed_screen(show)
    };

    let failed = "runtime error: feed.luau:5: boom";
    report_screen(
        &w,
        &app,
        (&first_desktop, "tile-1"),
        1,
        true,
        Some((failed, 5)),
        None,
    );
    let before = shown_in_other();
    assert!(!before.shown && before.problems.is_empty(), "{before:?}");

    let select = ProfileSelectMessage {
        profile_id: other_id.clone(),
        request_id: Uuid::new_v4().to_string(),
        ..ProfileSelectMessage::new()
    };
    let selected = app.request(
        &select,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == select.request_id,
    );
    assert!(selected.success, "{selected:?}");

    report_screen(
        &w,
        &app,
        (&other_desktop, "tile-1"),
        1,
        true,
        Some((failed, 5)),
        None,
    );
    let after = shown_in_other();
    assert!(after.shown, "{after:?}");
    assert_eq!(after.problems.len(), 1);
    assert_eq!(after.problems[0].text, failed);
}
