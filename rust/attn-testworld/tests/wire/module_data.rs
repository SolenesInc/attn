use attn_protocol::{
    ModuleDataChangeResult, ModuleDataChangedEvent, ModuleDataResult, ModuleProgramsResult,
};
use attn_testworld::{App, Client, World};
use serde_json::{Value, json};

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

#[test]
fn a_programs_changes_to_several_saved_names_are_all_kept_or_none() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");
    w.push_module("ledger", &[("module.toml", LEDGER), ("writer", WRITER)]);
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
