#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::path::PathBuf;

use attn_protocol::{
    ChangeModuleDataMessage, ChangeModuleDataResultEvent, ModuleDataChangeResult,
    ModuleDataChangedEvent, ModuleDataResult, ModuleFilesResult, ModuleInstallResult,
    ModuleProgramsResult, ModuleShowResult, ModuleSourcesEvent, ModuleUndoResult,
    ProfileActionResultMessage, ProfileCreateMessage,
};
use attn_testworld::{App, CLAUDE, Client, World, register_sessions};
use serde_json::{Value, json};
use uuid::Uuid;

const CHANGED: &str = "module_data_changed";

const LEDGER: &str = r#"
name  = "ledger"
title = "Ledger"

[data.a]
saved = true

[data.b]
saved = true

[data.c]

[data.ran]

[program.writer]
run  = ["./writer"]
when = "always"
"#;

const WRITER: &str = r#"#!/bin/sh
printf '{"changes":[{"put":["c"],"value":2},{"put":["a"],"value":2},{"remove":["b"]}]}\n'
printf '{"put":["ran"],"value":%s}\n' $$
cat >/dev/null
"#;

const AGENT: &str = "s1";

const NOTES: &str = "[data.notes]\nsaved = true\n";

const FEED: &str = r#"
name  = "feed"
title = "Feed"

[data.inbox]

[program.adapter]
run  = ["./adapter"]
when = "always"

"#;

const ADAPTER: &str = r#"#!/bin/sh
printf '{"put":["inbox","pid"],"value":%s}\n' "$$"
cat >/dev/null
"#;

const TASKS: &str = r#"
name  = "tasks"
title = "Tasks"

[data.todo]
saved = true

[data.done]
saved = true
"#;

#[test]
fn a_programs_changes_to_several_saved_names_are_all_kept_or_none() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");
    w.install_module("ledger", &[("module.toml", LEDGER), ("writer", WRITER)]);
    await_change(&app, "ran", |_| true);
    let _: ModuleProgramsResult = cli.run("module stop", writer());
    for name in ["a", "b", "c"] {
        let args = json!({"module": "ledger", "path": [name], "value": "1"});
        let put: ModuleDataChangeResult = cli.run("module data put", args);
        assert!(put.changed, "the put of {name} changed nothing");
        await_change(&app, name, |value| *value == json!(1));
    }
    app.take_events::<ModuleDataChangedEvent>(CHANGED);

    let failing = w.fail_module_data("ledger", "b");
    let heard = run_writer(&app, &cli);
    assert!(
        heard.is_empty(),
        "the app heard {heard:?} of changes that could not all be saved"
    );
    for name in ["a", "b", "c"] {
        assert_eq!(value(&cli, name), Some(json!(1)), "{name} after a refusal");
    }
    failing.mend();
    w.restart();
    let app = w.app();
    for name in ["a", "b"] {
        assert_eq!(value(&cli, name), Some(json!(1)), "{name} after a restart");
    }

    let heard = run_writer(&app, &cli);
    let [event] = &heard[..] else {
        panic!("the app heard {heard:?} of three changes in one line, want one event");
    };
    assert_eq!(event.changes.len(), 3, "{event:?}");
    w.restart();
    assert_eq!(value(&cli, "a"), Some(json!(2)), "a after saved changes");
    assert_eq!(value(&cli, "b"), None, "b after saved changes");
}

fn writer() -> Value {
    json!({"module": "ledger", "program": "writer"})
}

/// Runs the program once and gives the changes that the app heard of before the program's last put.
fn run_writer(app: &App, cli: &Client) -> Vec<ModuleDataChangedEvent> {
    let _: ModuleProgramsResult = cli.run("module start", writer());
    await_change(app, "ran", |_| true);
    let heard = app.take_events(CHANGED);
    let _: ModuleProgramsResult = cli.run("module stop", writer());
    heard
}

fn await_change(app: &App, name: &str, matches: impl Fn(&Value) -> bool) {
    app.await_event(CHANGED, |event: &ModuleDataChangedEvent| {
        let change = &event.changes[0];
        event.module == "ledger" && change.path == [name] && change.value.iter().any(&matches)
    });
}

fn value(cli: &Client, name: &str) -> Option<Value> {
    let args = json!({"module": "ledger", "path": [name]});
    let got: ModuleDataResult = cli.run("module data get", args);
    got.value
}

#[test]
fn a_put_reaches_the_app_as_one_change_and_saved_data_survives_a_restart() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");
    register_sessions(&w, &cli, &[AGENT]);
    push_feed(&w, NOTES);
    await_changed(&app, "feed", &["inbox", "pid"], |value| value.is_some());
    let _: ModuleProgramsResult = cli.run("module stop", json!({"module": "feed"}));

    let chat = json!({"title": "Ada", "messages": {"880": "hi"}});
    put(&cli, None, "feed", &["inbox", "chats", "12"], &chat);
    await_changed(&app, "feed", &["inbox", "chats", "12"], |value| {
        value == Some(&chat)
    });
    let _: ModuleProgramsResult = cli.run("module start", json!({"module": "feed"}));
    let started = await_changed(&app, "feed", &["inbox", "pid"], |value| value.is_some());
    assert_eq!(started.changes.len(), 1, "{started:?}");
    let chats = json!({"12": chat});
    assert_eq!(read(&cli, "feed", &["inbox", "chats"]), Some(chats));

    put(&cli, Some(AGENT), "feed", &["inbox", "seen"], &json!(true));
    let undeclared = json!({"module": "feed", "path": ["outbox", "x"], "value": "1"});
    let refused = cli.refusal("module data put", undeclared);
    assert_eq!(refused.code, "not_declared", "{}", refused.message);
    let call = json!("call Ada");
    put(&cli, Some(AGENT), "feed", &["notes", "today"], &call);
    await_changed(&app, "feed", &["notes", "today"], |value| {
        value == Some(&call)
    });

    let _: ModuleProgramsResult = cli.run("module stop", json!({"module": "feed"}));
    w.restart();
    let app = w.app();
    let sent = app.await_event("module_sources", |_: &ModuleSourcesEvent| true);
    let feed = sent.modules.iter().find(|module| module.module == "feed");
    let kept = json!(feed.expect("the feed module").data);
    assert_eq!(kept, json!({"notes": {"today": "call Ada"}}));
    assert_eq!(read(&cli, "feed", &["notes", "today"]), Some(call.clone()));
    let files: ModuleFilesResult = cli.run("module files", json!({"module": "feed"}));
    let saved = PathBuf::from(files.path)
        .parent()
        .unwrap()
        .with_file_name(".data")
        .join("feed/notes.json");
    let saved = fs::read_to_string(saved).unwrap();
    assert!(saved.contains(r#""today": "call Ada""#), "{saved}");

    push_feed(&w, "");
    await_changed(&app, "feed", &["notes"], |value| value.is_none());
    let _: ModuleUndoResult = cli.run("module undo", json!({"module": "feed"}));
    await_changed(&app, "feed", &["notes"], |value| {
        value == Some(&json!({"today": "call Ada"}))
    });
}

#[test]
fn a_screen_and_an_agent_change_all_data_that_the_module_declares() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");
    register_sessions(&w, &cli, &[AGENT]);
    w.install_module("tasks", &[("module.toml", TASKS)]);
    let profile = app.selected_profile();

    let at = json!({"at": "2026-12-20T09:05:00Z"});
    let done = ["done", "water"];
    let completed = change(&app, &profile, &done, Some(at.clone()));
    assert!(completed.success, "{completed:?}");
    await_changed(&app, "tasks", &done, |value| value == Some(&at));
    let undone = change(&app, &profile, &done, None);
    assert!(undone.success, "{undone:?}");
    await_changed(&app, "tasks", &done, |value| value.is_none());
    let again = change(&app, &profile, &done, None);
    assert!(again.success, "{again:?}");
    let refused = change(&app, &profile, &["later", "water"], Some(json!(true)));
    assert!(!refused.success, "{refused:?}");
    let why = refused.error.unwrap();
    assert!(why.contains("declares no data"), "{why}");

    let check = json!({"title": "check"});
    for path in [["todo", "-100123"], ["done", "a.b/c"]] {
        for caller in [None, Some(AGENT)] {
            put(&cli, caller, "tasks", &path, &check);
            assert_eq!(read(&cli, "tasks", &path), Some(check.clone()));
            let args = json!({"module": "tasks", "path": path});
            let removed: ModuleDataChangeResult = match caller {
                Some(agent) => cli.run_as(agent, "module data remove", args),
                None => cli.run("module data remove", args),
            };
            assert!(removed.changed, "{caller:?} removed nothing at {path:?}");
            assert_eq!(read(&cli, "tasks", &path), None);
        }
    }

    for path in [
        json!("todo/milk"),
        json!([]),
        json!(["todo", ""]),
        json!(["todo", 1]),
    ] {
        for (command, value) in [
            ("module data get", None),
            ("module data put", Some("1")),
            ("module data remove", None),
        ] {
            let mut args = json!({"module": "tasks", "path": path});
            if let Some(value) = value {
                args["value"] = value.into();
            }
            let refused = cli.refusal(command, args);
            assert_eq!(refused.code, "bad_path", "{command} {path}: {refused:?}");
        }
    }

    let other = ProfileCreateMessage {
        name: "Other".into(),
        request_id: Uuid::new_v4().to_string(),
        ..ProfileCreateMessage::new()
    };
    let made = app.request(
        &other,
        "profile_action_result",
        |result: &ProfileActionResultMessage| result.request_id == other.request_id,
    );
    let hidden = change(
        &app,
        made.profile.unwrap().id.as_str(),
        &done,
        Some(json!(true)),
    );
    assert!(!hidden.success, "a screen wrote to a profile not shown");
}

#[test]
fn a_module_program_reads_its_own_profiles_garden_with_attn_when_several_profiles_exist() {
    let mut w = World::new(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");
    let first_id = app.initial.profiles.as_ref().unwrap()[0].id.clone();

    let second = ProfileCreateMessage {
        name: "Second".into(),
        request_id: Uuid::new_v4().to_string(),
        ..ProfileCreateMessage::new()
    };
    let made = app.request(
        &second,
        "profile_action_result",
        |result: &ProfileActionResultMessage| result.request_id == second.request_id,
    );
    let second_id = made.profile.expect("second profile").id;

    let run_in = |profile: &str, command: &str, args: Value| -> Value {
        cli.run_in_profile(profile, command, args)
    };

    let own = run_in(
        first_id.as_str(),
        "seed plant",
        json!({"title": "Own lantern seed"}),
    );
    let own_id = own["id"].as_str().unwrap().to_owned();
    run_in(
        second_id.as_str(),
        "seed plant",
        json!({"title": "Other lantern seed"}),
    );

    let manifest = r#"
name  = "reader"
title = "Reader"

[data.out]

[program.worker]
run  = ["./worker"]
when = "always"
"#;
    let script = format!(
        r#"#!/bin/sh
found=$(attn seed search lantern --profile "$ATTN_MODULE_PROFILE" --json 2>search.err | tr '\n' ' ')
search_rc=$?
shown=$("$ATTN_WRAPPER_PATH" seed show "{own_id}" --profile "$ATTN_MODULE_PROFILE" --json 2>show.err | tr '\n' ' ')
show_rc=$?
search_err=$(tr '\n' ' ' < search.err | sed 's/\\/\\\\/g; s/"/\\"/g')
show_err=$(tr '\n' ' ' < show.err | sed 's/\\/\\\\/g; s/"/\\"/g')
printf '{{"put":["out","profile"],"value":"%s"}}\n' "$ATTN_MODULE_PROFILE"
printf '{{"put":["out","wrapper"],"value":"%s"}}\n' "$ATTN_WRAPPER_PATH"
printf '{{"put":["out","diag"],"value":"search_rc=%d show_rc=%d search_err=%s show_err=%s"}}\n' "$search_rc" "$show_rc" "$search_err" "$show_err"
[ -n "$found" ] && printf '{{"put":["out","search"],"value":%s}}\n' "$found"
[ -n "$shown" ] && printf '{{"put":["out","show"],"value":%s}}\n' "$shown"
printf '{{"put":["out","done"],"value":true}}\n'
cat >/dev/null
"#
    );
    let folder = w.write_folder("reader", &[("module.toml", manifest), ("worker", &script)]);
    run_in(
        first_id.as_str(),
        "module install",
        json!({"source": folder}),
    );

    await_changed(&app, "reader", &["out", "done"], |v| {
        v == Some(&json!(true))
    });
    let diag = run_in(
        first_id.as_str(),
        "module data get",
        json!({"module": "reader", "path": ["out", "diag"]}),
    );
    let show = run_in(
        first_id.as_str(),
        "module data get",
        json!({"module": "reader", "path": ["out", "show"]}),
    );
    let shown = show
        .get("value")
        .unwrap_or_else(|| panic!("no show value; diag={diag}"));
    assert_eq!(shown["seed"]["id"], own_id, "diag={diag}");
    assert_eq!(shown["seed"]["title"], "Own lantern seed", "diag={diag}");

    let search = run_in(
        first_id.as_str(),
        "module data get",
        json!({"module": "reader", "path": ["out", "search"]}),
    );
    let hits = search["value"]["hits"].as_array().expect("hits array");
    assert_eq!(hits.len(), 1, "only own profile's seed: {hits:?}");
    assert_eq!(hits[0]["seed"]["id"], own_id);

    let profile = run_in(
        first_id.as_str(),
        "module data get",
        json!({"module": "reader", "path": ["out", "profile"]}),
    );
    assert_eq!(profile["value"], first_id.as_str());

    let wrapper = run_in(
        first_id.as_str(),
        "module data get",
        json!({"module": "reader", "path": ["out", "wrapper"]}),
    );
    assert!(
        wrapper["value"]
            .as_str()
            .is_some_and(|path| path.ends_with("/attn")),
        "ATTN_WRAPPER_PATH should name attn, got {wrapper:?}"
    );
}

#[test]
fn a_module_value_is_kept_when_a_version_starts_saving_its_name() {
    let journal_manifest = "name = \"journal\"\ntitle = \"Journal test\"\n\n[data.permanent]\nsaved = true\n\n[data.draft]\n";
    let journal_saving_drafts = format!("{journal_manifest}saved = true\n");

    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");
    w.install_module("journal-v1", &[("module.toml", journal_manifest)]);
    put(&cli, None, "journal", &["permanent"], &json!(7));
    put(&cli, None, "journal", &["draft"], &json!(11));

    let second = w.write_folder("journal-v2", &[("module.toml", &journal_saving_drafts)]);
    let files: ModuleFilesResult = cli.run("module files", json!({"module": "journal"}));
    let draft_path = PathBuf::from(files.path)
        .parent()
        .unwrap()
        .with_file_name(".data")
        .join("journal/draft.json");
    fs::create_dir_all(draft_path.join("in-the-way")).unwrap();

    let refused = cli.refusal("module install", json!({"source": second}));
    assert_eq!(refused.code, "not_saved", "{}", refused.message);
    assert!(
        refused
            .message
            .starts_with("Could not save \"draft\" in Journal test. ")
            && refused.message.ends_with(". The running version stays."),
        "{}",
        refused.message
    );
    let shown: ModuleShowResult = cli.run("module show", json!({"module": "journal"}));
    assert_eq!(shown.module.running, 1);
    assert_eq!(read(&cli, "journal", &["draft"]), Some(json!(11)));
    assert_eq!(read(&cli, "journal", &["permanent"]), Some(json!(7)));

    fs::remove_dir_all(&draft_path).unwrap();
    let installed: ModuleInstallResult = cli.run("module install", json!({"source": second}));
    assert!(installed.ran, "{installed:?}");
    let repeat: ModuleDataChangeResult = cli.run(
        "module data put",
        json!({"module": "journal", "path": ["draft"], "value": "11"}),
    );
    assert!(!repeat.changed);

    w.restart();
    let cli = w.client();
    assert_eq!(read(&cli, "journal", &["draft"]), Some(json!(11)));
    assert_eq!(read(&cli, "journal", &["permanent"]), Some(json!(7)));

    let _: ModuleUndoResult = cli.run("module undo", json!({"module": "journal"}));
    put(&cli, None, "journal", &["draft"], &json!(12));
    let failing = w.fail_module_data("journal", "draft");
    let refused = cli.refusal("module undo", json!({"module": "journal", "to": 2}));
    assert_eq!(refused.code, "not_saved", "{}", refused.message);
    assert!(
        refused.message.ends_with(". The running version stays."),
        "{}",
        refused.message
    );
    let shown: ModuleShowResult = cli.run("module show", json!({"module": "journal"}));
    assert_eq!(shown.module.running, 1);
    failing.mend();

    let _: ModuleUndoResult = cli.run("module undo", json!({"module": "journal", "to": 2}));
    w.restart();
    let cli = w.client();
    assert_eq!(read(&cli, "journal", &["draft"]), Some(json!(12)));
}

fn push_feed(w: &World, notes: &str) {
    let manifest = format!("{FEED}{notes}");
    let files = [("module.toml", &*manifest), ("adapter", ADAPTER)];
    w.install_module("feed", &files);
}

fn put(cli: &Client, caller: Option<&str>, module: &str, path: &[&str], value: &Value) {
    let args = json!({"module": module, "path": path, "value": value.to_string()});
    let put: ModuleDataChangeResult = match caller {
        Some(agent) => cli.run_as(agent, "module data put", args),
        None => cli.run("module data put", args),
    };
    assert!(put.changed, "the put of {path:?} changed nothing");
}

fn read(cli: &Client, module: &str, path: &[&str]) -> Option<Value> {
    let args = json!({"module": module, "path": path});
    let got: ModuleDataResult = cli.run("module data get", args);
    got.value
}

fn await_changed(
    app: &App,
    module: &str,
    path: &[&str],
    matches: impl Fn(Option<&Value>) -> bool,
) -> ModuleDataChangedEvent {
    app.await_event(CHANGED, |event: &ModuleDataChangedEvent| {
        let change = &event.changes[0];
        event.module == module && change.path == path && matches(change.value.as_ref())
    })
}

fn change(
    app: &App,
    profile: &str,
    path: &[&str],
    value: Option<Value>,
) -> ChangeModuleDataResultEvent {
    let request = ChangeModuleDataMessage {
        profile_id: attn_protocol::ProfileRef::new(profile),
        module: "tasks".into(),
        path: path.iter().map(|part| (*part).to_owned()).collect(),
        value,
        request_id: Some(Uuid::new_v4().to_string()),
        ..ChangeModuleDataMessage::new()
    };
    app.request(
        &request,
        "change_module_data_result",
        |result: &ChangeModuleDataResultEvent| result.request_id == request.request_id,
    )
}
