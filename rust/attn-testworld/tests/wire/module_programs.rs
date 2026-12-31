#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::path::Path;
use std::process::Command;

use attn_protocol::{
    ModuleDataChangedEvent, ModuleForkResult, ModuleInstallResult, ModuleProgramSetMessage,
    ModuleProgramSetResultEvent, ModuleProgramsEvent, ModuleProgramsResult, ModuleSourceEvent,
    ModuleSourcesEvent, ModuleUndoResult,
};
use attn_test_programs::write_program;
use attn_testworld::{App, Client, World};
use serde_json::{Value, json};
use uuid::Uuid;

const FEED_MANIFEST: &str = r#"name  = "feed"
title = "Feed"

[data.inbox]

[program.adapter]
run  = ["./adapter"]
when = "always"
"#;

const PAIR_MANIFEST: &str = r#"name  = "feed"
title = "Feed"

[screen.feed]
script = "feed.luau"
place  = "tile"

[data.inbox]

[program.one]
run  = ["./adapter"]
when = "always"

[program.two]
run  = ["./adapter"]
when = "always"
"#;

fn feed_adapter(ctl: &Path, note: &str) -> String {
    let ctl = ctl.to_str().unwrap();
    format!(
        r#"#!/bin/sh
printf '%s\n' "{note}" > "{ctl}/note"
printf '{{"put":["inbox","pid"],"value":%s}}\n' "$$"
printf '{{"put":["inbox","files"],"value":"%s"}}\n' "$ATTN_MODULE_FILES"
cat >/dev/null
if [ -f "{ctl}/farewell" ]; then
  [ -p "{ctl}/gate" ] && read -r _ < "{ctl}/gate"
  printf '{{"put":["inbox","last"],"value":%s}}\n' "$$"
fi
"#
    )
}

fn pair_adapter() -> &'static str {
    "#!/bin/sh\nprintf '{\"put\":[\"inbox\",\"%s\"],\"value\":%s}\\n' \"$ATTN_MODULE_PROGRAM\" \"$$\"\nwhile IFS= read -r line; do :; done\nprintf '{\"put\":[\"inbox\",\"ended-%s\"],\"value\":%s}\\n' \"$ATTN_MODULE_PROGRAM\" \"$$\"\n"
}

fn await_connected_put(app: &App, name: &str) -> i64 {
    let sources = app.await_event("module_sources", |event: &ModuleSourcesEvent| {
        event.modules.iter().any(|m| m.module == "feed")
    });
    if let Some(pid) = sources
        .modules
        .iter()
        .find(|m| m.module == "feed")
        .and_then(|m| m.data.get("inbox"))
        .and_then(|inbox| inbox.get(name))
        .and_then(Value::as_i64)
    {
        return pid;
    }
    let event = app.await_event("module_data_changed", |event: &ModuleDataChangedEvent| {
        event.module == "feed" && event.changes.iter().any(|c| c.path == ["inbox", name])
    });
    event
        .changes
        .iter()
        .find(|c| c.path == ["inbox", name])
        .and_then(|c| c.value.as_ref())
        .and_then(Value::as_i64)
        .unwrap()
}

fn await_pid_other_than(app: &App, previous: Option<i64>) -> i64 {
    let event = app.await_event("module_data_changed", |event: &ModuleDataChangedEvent| {
        event.module == "feed"
            && event.changes.iter().any(|c| {
                c.path == ["inbox", "pid"]
                    && c.value
                        .as_ref()
                        .and_then(Value::as_i64)
                        .is_some_and(|v| previous.is_none_or(|p| v != p))
            })
    });
    event
        .changes
        .iter()
        .find(|c| c.path == ["inbox", "pid"])
        .and_then(|c| c.value.as_ref())
        .and_then(Value::as_i64)
        .unwrap()
}

fn await_pid(app: &App) -> i64 {
    await_pid_other_than(app, None)
}

fn await_put(app: &App, name: &str) {
    app.await_event("module_data_changed", |event: &ModuleDataChangedEvent| {
        event.module == "feed" && event.changes.iter().any(|c| c.path == ["inbox", name])
    });
}

fn programs_map(cli: &Client) -> BTreeMap<String, attn_protocol::ModuleProgramListing> {
    let listed: ModuleProgramsResult = cli.run("module programs", json!({"module": "feed"}));
    listed
        .programs
        .into_iter()
        .map(|p| (p.program.clone(), p))
        .collect()
}

#[test]
fn a_started_program_runs_the_new_files_after_an_install_and_an_undo() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");

    let ctl = w.path("adapter-control");
    fs::create_dir_all(&ctl).unwrap();
    let src = w.write_folder(
        "feed-src",
        &[
            ("module.toml", FEED_MANIFEST),
            ("adapter", &feed_adapter(&ctl, "initial")),
        ],
    );
    let _: ModuleInstallResult = cli.run("module install", json!({"source": src}));
    app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "feed" && event.version == 1
    });
    app.await_event("module_programs", |event: &ModuleProgramsEvent| {
        event.module == "feed"
            && event.programs.len() == 1
            && event.programs[0].state == attn_protocol::ModuleProgramStatus::Started
    });
    let mut pid = await_pid(&app);

    fs::write(ctl.join("farewell"), "").unwrap();
    let gate = ctl.join("gate");
    assert!(
        Command::new("mkfifo")
            .arg(&gate)
            .status()
            .unwrap()
            .success()
    );

    let copy1 = w.path("copy1");
    let _: ModuleForkResult = cli.run("module fork", json!({"module": "feed", "to": copy1}));
    let copy2 = w.path("copy2");

    for (what, note, step, want_version) in [
        ("first install", "pushed-one", 1_u8, 2_i64),
        ("second install", "pushed-two", 2_u8, 3_i64),
        ("undo", "pushed-one", 3_u8, 2_i64),
    ] {
        let ended = w.pause_at("module-program-ended");
        match step {
            1 => {
                write_program(
                    copy1.join("adapter"),
                    feed_adapter(&ctl, "pushed-one"),
                    0o755,
                );
                let _: ModuleInstallResult = cli.run("module install", json!({"source": copy1}));
            }
            2 => {
                let _: ModuleForkResult =
                    cli.run("module fork", json!({"module": "feed", "to": copy2}));
                write_program(
                    copy2.join("adapter"),
                    feed_adapter(&ctl, "pushed-two"),
                    0o755,
                );
                let _: ModuleInstallResult = cli.run("module install", json!({"source": copy2}));
            }
            _ => {
                let _: ModuleUndoResult = cli.run("module undo", json!({"module": "feed"}));
            }
        }
        app.await_event("module_source", |event: &ModuleSourceEvent| {
            event.module == "feed" && event.version == want_version
        });
        app.await_event("module_programs", |event: &ModuleProgramsEvent| {
            event.module == "feed"
                && event.programs.len() == 1
                && event.programs[0].state == attn_protocol::ModuleProgramStatus::Started
        });
        let listed = programs_map(&cli);
        let prog = &listed["adapter"];
        assert_eq!(
            prog.state,
            attn_protocol::ModuleProgramState::Starting,
            "{what}: {prog:?}"
        );
        assert_eq!(prog.pid, Some(pid), "{what}: {prog:?}");

        let _ = OpenOptions::new().write(true).open(&gate).unwrap();
        let held = ended.held();
        let listed = programs_map(&cli);
        let prog = &listed["adapter"];
        assert_eq!(
            prog.state,
            attn_protocol::ModuleProgramState::Starting,
            "{what} after exit: {prog:?}"
        );
        assert_eq!(prog.pid, None, "{what} after exit: {prog:?}");

        let again: ModuleInstallResult = cli.run("module reload", json!({"module": "feed"}));
        assert!(again.waiting.is_empty(), "{what}: {again:?}");

        held.release();
        ended.disarm();
        let next = await_pid_other_than(&app, Some(pid));
        assert_ne!(next, pid, "{what}: same pid");
        let got_note = fs::read_to_string(ctl.join("note")).unwrap();
        assert_eq!(got_note.trim(), note, "{what}");
        let listed = programs_map(&cli);
        let prog = &listed["adapter"];
        assert_eq!(
            prog.state,
            attn_protocol::ModuleProgramState::Running,
            "{what}: {prog:?}"
        );
        assert_eq!(prog.pid, Some(next), "{what}: {prog:?}");
        pid = next;
    }
    fs::remove_file(&gate).unwrap();

    w.restart();
    let (app, cli) = (w.app(), w.client());
    let restarted = await_connected_put(&app, "pid");
    assert_eq!(
        programs_map(&cli)["adapter"].state,
        attn_protocol::ModuleProgramState::Running
    );
    assert_eq!(programs_map(&cli)["adapter"].pid, Some(restarted));

    let stop_req = ModuleProgramSetMessage {
        module: "feed".into(),
        program: "adapter".into(),
        running: false,
        request_id: Some(Uuid::new_v4().to_string()),
        ..ModuleProgramSetMessage::new()
    };
    let stopped = app.request(
        &stop_req,
        "module_program_set_result",
        |r: &ModuleProgramSetResultEvent| r.request_id == stop_req.request_id,
    );
    assert!(stopped.success, "{stopped:?}");
    assert_eq!(
        stopped.program.unwrap().state,
        attn_protocol::ModuleProgramState::Stopped
    );

    let start_req = ModuleProgramSetMessage {
        module: "feed".into(),
        program: "adapter".into(),
        running: true,
        request_id: Some(Uuid::new_v4().to_string()),
        ..ModuleProgramSetMessage::new()
    };
    let started = app.request(
        &start_req,
        "module_program_set_result",
        |r: &ModuleProgramSetResultEvent| r.request_id == start_req.request_id,
    );
    assert!(started.success, "{started:?}");
    let after_start = await_pid_other_than(&app, Some(restarted));
    assert_ne!(after_start, restarted);
}

#[test]
fn modules_start_a_new_program_in_the_version_that_adds_it_and_leave_a_stopped_one_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let checker = dir.path().join("checker");
    write_program(&checker, "#!/bin/sh\nexit 0\n", 0o755);
    let mut w = World::with_env(&[], &[("ATTN_MODULE_CHECK_BIN", checker.to_str().unwrap())]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");

    let src = w.write_folder(
        "pair",
        &[
            ("module.toml", PAIR_MANIFEST),
            (
                "feed.luau",
                "local ui = require(\"@rune/ui\")\nreturn { render = function() return ui.text(\"pair\") end }\n",
            ),
            ("adapter", pair_adapter()),
        ],
    );
    let _: ModuleInstallResult = cli.run("module install", json!({"source": src}));
    await_put(&app, "one");
    await_put(&app, "two");

    let ended = w.pause_at("module-program-ended");
    let _: ModuleProgramsResult =
        cli.run("module stop", json!({"module": "feed", "program": "one"}));
    await_put(&app, "ended-one");
    ended.held().release();
    ended.disarm();
    let require_one_stopped = |cli: &Client, after: &str, others: &[&str]| {
        let listed = programs_map(cli);
        assert_eq!(listed.len(), others.len() + 1, "{after}: {listed:?}");
        assert_eq!(
            listed["one"].state,
            attn_protocol::ModuleProgramState::Stopped,
            "{after}: {:?}",
            listed["one"]
        );
        assert_eq!(listed["one"].pid, None, "{after}: {:?}", listed["one"]);
        for other in others {
            assert_eq!(
                listed[*other].state,
                attn_protocol::ModuleProgramState::Running,
                "{after}: {other} {:?}",
                listed[*other]
            );
        }
    };
    require_one_stopped(&cli, "stop one", &["two"]);

    let with_three =
        format!("{PAIR_MANIFEST}\n[program.three]\nrun  = [\"./adapter\"]\nwhen = \"always\"\n");
    fs::write(src.join("module.toml"), &with_three).unwrap();
    let installed: ModuleInstallResult = cli.run("module reload", json!({"module": "feed"}));
    assert_eq!(installed.version, 2);
    await_put(&app, "three");
    require_one_stopped(&cli, "push adding three", &["two", "three"]);

    let ended = w.pause_at("module-program-ended");
    let _: ModuleUndoResult = cli.run("module undo", json!({"module": "feed"}));
    await_put(&app, "ended-three");
    ended.held().release();
    ended.disarm();
    require_one_stopped(&cli, "undo removing three", &["two"]);

    let _: ModuleUndoResult = cli.run("module undo", json!({"module": "feed", "to": 2}));
    await_put(&app, "three");
    require_one_stopped(&cli, "undo back to version 2", &["two", "three"]);

    w.restart();
    let (app, cli) = (w.app(), w.client());
    await_connected_put(&app, "three");
    require_one_stopped(&cli, "restart", &["two", "three"]);
}
