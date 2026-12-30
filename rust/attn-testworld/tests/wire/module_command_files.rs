#![allow(clippy::disallowed_methods)]

use std::fs;
use std::path::Path;

use attn_protocol::{
    ModuleCommandRunResult, ModuleOpenResult, RunModuleCommandMessage, RunModuleCommandResultEvent,
};
use attn_testworld::{App, CLAUDE, World};
use serde_json::{Value, json};
use uuid::Uuid;

const TAKES_MANIFEST: &str = r#"name  = "takes"
title = "Takes"

[screen.both]
surface = "shown"
place   = "tile"

[data.shown]

[program.keeper]
run  = ["./keeper"]
when = "always"

[command.compare]
program = "keeper"
args    = { left = "file", right = "file" }
"#;

const TAKES_ON_CALL_MANIFEST: &str = r#"name  = "takes"
title = "Takes"

[screen.both]
surface = "shown"
place   = "tile"

[data.shown]

[program.keeper]
run  = ["./keeper"]
when = "on-call"

[command.compare]
program = "keeper"
args    = { left = "file", "also?" = ["file"], "pair?" = { right = "file" } }
"#;

const KEEPER: &str = r#"#!/bin/sh
printf 'started\n' >> STARTED
while IFS= read -r line; do
  printf '%s\n' "$line" >> CALLS
  id=$(printf '%s\n' "$line" | sed 's/.*"run":"\([^"]*\)".*/\1/')
  printf '{"run":"%s","outcome":"ok"}\n' "$id"
done
"#;

#[test]
fn an_agent_hands_files_to_a_modules_command_by_their_path() {
    let mut home = World::new(&[]);
    let outpost = World::new(&[CLAUDE]);
    let app = home.app();
    let paired = home.pair_outpost(&app, "studio", &outpost);
    app.set("modules_enabled", "true");

    let calls = home.path("calls");
    let started = home.path("started");
    let keeper = KEEPER
        .replace("CALLS", calls.to_str().unwrap())
        .replace("STARTED", started.to_str().unwrap());
    home.install_module(
        "takes",
        &[("module.toml", TAKES_MANIFEST), ("keeper", &keeper)],
    );

    let outpost_shop = outpost.path("shop");
    let outpost_cut = outpost_shop.join("cut");
    fs::create_dir_all(&outpost_cut).unwrap();
    fs::write(outpost_shop.join("first.mp4"), "outpost first").unwrap();
    fs::write(outpost_cut.join("second.mp4"), "outpost second").unwrap();

    let home_shop = home.path("shop");
    let home_cut = home_shop.join("cut");
    fs::create_dir_all(&home_cut).unwrap();
    fs::write(home_shop.join("first.mp4"), "home first").unwrap();
    fs::write(home_cut.join("second.mp4"), "home second").unwrap();

    let session = home.spawn(&app, CLAUDE, &outpost_shop, |spawn| {
        spawn.host = Some(paired.id.clone());
    });
    let terminal = app.terminal(&session);
    let takes = r#"{"left": "../first.mp4", "right": "second.mp4"}"#;

    let want_outpost = json!({
        "left": {"path": outpost_shop.join("first.mp4"), "machine": paired.id},
        "right": {"path": outpost_cut.join("second.mp4"), "machine": paired.id},
    });
    let want_home = json!({
        "left": {"path": home_shop.join("first.mp4")},
        "right": {"path": home_cut.join("second.mp4")},
    });

    let ran = outpost.attn_in_terminal(
        &outpost_cut,
        &terminal,
        &["module", "run", "takes", "compare", takes],
    );
    assert!(ran.accepted, "module run on outpost: {}", ran.stderr);
    assert_eq!(last_call_args(&calls), want_outpost);
    assert!(
        !has_cached_files(&home.data().join("file-cache/files")),
        "outpost file was copied to the home"
    );

    let ran = home.attn_in(&home_cut, &["module", "run", "takes", "compare", takes], "");
    assert!(ran.accepted, "module run at home: {}", ran.stderr);
    assert_eq!(last_call_args(&calls), want_home);

    let opened_out = outpost.attn_in_terminal(
        &outpost_cut,
        &terminal,
        &["module", "open", "takes", "both", "--json"],
    );
    assert!(opened_out.accepted, "module open: {}", opened_out.stderr);
    let opened: ModuleOpenResult = serde_json::from_str(&opened_out.stdout).unwrap();
    let tile = format!("{}/{}", opened.desktop_id, opened.tile_id);

    let ran = outpost.attn_in_terminal(
        &outpost_cut,
        &terminal,
        &["tile", "call", &tile, "compare", takes],
    );
    assert!(ran.accepted, "tile call on outpost: {}", ran.stderr);
    assert_eq!(last_call_args(&calls), want_outpost);
    assert!(
        !has_cached_files(&home.data().join("file-cache/files")),
        "outpost file was copied on tile call"
    );

    let ran = home.attn_in(&home_cut, &["tile", "call", &tile, "compare", takes], "");
    assert!(ran.accepted, "tile call at home: {}", ran.stderr);
    assert_eq!(last_call_args(&calls), want_home);

    let module_shown = home.attn(&["module", "show", "takes"], "");
    assert!(
        module_shown.accepted,
        "module show: {}",
        module_shown.stderr
    );
    assert!(
        module_shown.stdout.contains("left    file"),
        "{}",
        module_shown.stdout
    );
    assert!(
        module_shown.stdout.contains("right   file"),
        "{}",
        module_shown.stdout
    );

    let tile_shown = home.attn(&["tile", "show", &tile, "compare"], "");
    assert!(tile_shown.accepted, "tile show: {}", tile_shown.stderr);
    assert!(
        tile_shown.stdout.contains("\"left\": \"file\""),
        "{}",
        tile_shown.stdout
    );
    assert!(
        tile_shown.stdout.contains("\"right\": \"file\""),
        "{}",
        tile_shown.stdout
    );
}

#[test]
fn a_command_takes_files_in_lists_tables_and_optional_fields_and_refuses_missing_ones() {
    let mut home = World::new(&[]);
    let outpost = World::new(&[CLAUDE]);
    let app = home.app();
    let paired = home.pair_outpost(&app, "studio", &outpost);
    app.set("modules_enabled", "true");

    let calls = home.path("calls");
    let started = home.path("started");
    let keeper = KEEPER
        .replace("CALLS", calls.to_str().unwrap())
        .replace("STARTED", started.to_str().unwrap());
    home.install_module(
        "takes",
        &[("module.toml", TAKES_ON_CALL_MANIFEST), ("keeper", &keeper)],
    );

    let home_shop = home.path("shop");
    fs::create_dir_all(&home_shop).unwrap();
    fs::write(home_shop.join("a.mp4"), "a").unwrap();
    fs::write(home_shop.join("b.mp4"), "b").unwrap();

    let outpost_shop = outpost.path("shop");
    fs::create_dir_all(&outpost_shop).unwrap();
    fs::write(outpost_shop.join("c.mp4"), "c").unwrap();

    let session = home.spawn(&app, CLAUDE, &outpost_shop, |spawn| {
        spawn.host = Some(paired.id.clone());
    });
    let terminal = app.terminal(&session);

    let home_name = app.initial.home_name.clone().unwrap();

    let gone_home = home_shop.join("gone.mp4");
    for (args, want) in [
        (
            r#"{"left": "gone.mp4"}"#,
            format!(
                "args.left: there is no file at {} on {home_name}",
                gone_home.display()
            ),
        ),
        (
            r#"{"left": "a.mp4", "also": ["b.mp4", "gone.mp4"]}"#,
            format!(
                "args.also[1]: there is no file at {} on {home_name}",
                gone_home.display()
            ),
        ),
        (
            r#"{"left": 7}"#,
            "args.left must be the path of a file, not the number 7".to_owned(),
        ),
        (
            r#"{"left": {"name": "a.mp4"}}"#,
            "args.left must be the path of a file, not a table".to_owned(),
        ),
        (
            r#"{}"#,
            "args.left is missing; it must be the path of a file".to_owned(),
        ),
    ] {
        let refused = home.attn_in(&home_shop, &["module", "run", "takes", "compare", args], "");
        assert!(!refused.accepted, "{args} was accepted");
        assert!(
            refused.stderr.contains(&want),
            "{args} stderr = {:?}, want {:?}",
            refused.stderr,
            want
        );
    }

    let gone_outpost = outpost_shop.join("gone.mp4");
    let refused = outpost.attn_in_terminal(
        &outpost_shop,
        &terminal,
        &[
            "module",
            "run",
            "takes",
            "compare",
            r#"{"left": "gone.mp4"}"#,
        ],
    );
    let want_outpost_gone = format!(
        "args.left: there is no file at {} on studio",
        gone_outpost.display()
    );
    assert!(!refused.accepted, "missing outpost file was accepted");
    assert!(
        refused.stderr.contains(&want_outpost_gone),
        "outpost stderr = {:?}, want {:?}",
        refused.stderr,
        want_outpost_gone
    );

    let relative_from_screen = run_from_screen(&app, json!({"left": "a.mp4"}));
    assert!(
        !relative_from_screen.success,
        "relative path from screen was accepted"
    );
    let screen_err = relative_from_screen.error.unwrap_or_default();
    assert!(
        screen_err.contains("args.left:")
            && screen_err.contains("\"a.mp4\" is relative")
            && !screen_err.contains("{args}"),
        "screen relative error = {screen_err:?}"
    );

    assert!(
        !started.exists(),
        "on-call program started despite every call being refused"
    );

    let ran = home.attn_in(
        &home_shop,
        &[
            "module",
            "run",
            "takes",
            "compare",
            r#"{"left": "a.mp4", "also": ["./b.mp4", "a.mp4"], "pair": {"right": "b.mp4"}}"#,
            "--run",
            "r-keep",
            "--json",
        ],
        "",
    );
    assert!(ran.accepted, "list/table run failed: {}", ran.stderr);
    let kept: ModuleCommandRunResult = serde_json::from_str(&ran.stdout).unwrap();
    assert_eq!(kept.outcome, "ok");
    let at_home = |name: &str| json!({"path": home_shop.join(name)});
    assert_eq!(
        last_call_args(&calls),
        json!({
            "left": at_home("a.mp4"),
            "also": [at_home("b.mp4"), at_home("a.mp4")],
            "pair": {"right": at_home("b.mp4")},
        })
    );

    let ran = home.attn_in(
        &home_shop,
        &["module", "run", "takes", "compare", r#"{"left": "a.mp4"}"#],
        "",
    );
    assert!(ran.accepted, "optional omitted run failed: {}", ran.stderr);
    assert_eq!(last_call_args(&calls), json!({"left": at_home("a.mp4")}));

    let count_before_repeat = call_count(&calls);
    fs::remove_file(home_shop.join("a.mp4")).unwrap();
    let repeated = home.attn_in(
        &home_shop,
        &[
            "module",
            "run",
            "takes",
            "compare",
            r#"{"left": "a.mp4"}"#,
            "--run",
            "r-keep",
            "--json",
        ],
        "",
    );
    assert!(
        repeated.accepted,
        "repeated run after deletion failed: {}",
        repeated.stderr
    );
    let replayed: ModuleCommandRunResult = serde_json::from_str(&repeated.stdout).unwrap();
    assert_eq!(replayed.outcome, "ok");
    assert_eq!(call_count(&calls), count_before_repeat);

    let outpost_subject = json!({
        "path": outpost_shop.join("c.mp4"),
        "machine": paired.id,
    });
    let from_screen = run_from_screen(&app, json!({"left": outpost_subject}));
    assert!(
        from_screen.success,
        "outpost subject refused: {:?}",
        from_screen.error
    );
    assert_eq!(last_call_args(&calls), json!({"left": outpost_subject}));

    let home_subject = at_home("b.mp4");
    let from_screen = run_from_screen(&app, json!({"left": home_subject}));
    assert!(
        from_screen.success,
        "home subject refused: {:?}",
        from_screen.error
    );
    assert_eq!(last_call_args(&calls), json!({"left": home_subject}));

    let from_screen = run_from_screen(&app, json!({"left": home_shop.join("b.mp4")}));
    assert!(
        from_screen.success,
        "absolute home string from screen refused: {:?}",
        from_screen.error
    );
    assert_eq!(last_call_args(&calls), json!({"left": home_subject}));
}

fn run_from_screen(app: &App, args: Value) -> RunModuleCommandResultEvent {
    let request = RunModuleCommandMessage {
        profile_id: app.selected_profile(),
        module: "takes".into(),
        command: "compare".into(),
        run_id: Uuid::new_v4().to_string(),
        args: Some(serde_json::from_value(args).unwrap()),
        request_id: Some(Uuid::new_v4().to_string()),
        ..RunModuleCommandMessage::new()
    };
    app.request(
        &request,
        "run_module_command_result",
        |answer: &RunModuleCommandResultEvent| answer.request_id == request.request_id,
    )
}

fn call_lines(calls: &Path) -> Vec<String> {
    let content = fs::read_to_string(calls).unwrap();
    content
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_owned)
        .collect()
}

fn call_count(calls: &Path) -> usize {
    call_lines(calls).len()
}

fn last_call_args(calls: &Path) -> Value {
    let lines = call_lines(calls);
    let last: Value = serde_json::from_str(lines.last().unwrap()).unwrap();
    last["args"].clone()
}

fn has_cached_files(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() || (path.is_dir() && has_cached_files(&path)) {
            return true;
        }
    }
    false
}
