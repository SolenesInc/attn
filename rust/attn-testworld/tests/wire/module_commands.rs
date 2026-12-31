#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::time::Duration;

use attn_protocol::{
    ModuleCommandRunResult, ModuleDataChangedEvent, ModuleProgramsResult, ModuleSourceEvent,
    ModuleSourcesEvent, RunModuleCommandMessage, RunModuleCommandResultEvent,
};
use attn_testworld::{App, Client, World, register_sessions};
use serde_json::{Value, json};
use uuid::Uuid;

const AGENT: &str = "s1";

const DESK: &str = r#"
name  = "desk"
title = "Desk"

[data.inbox]

[program.adapter]
run  = ["./adapter"]
when = "always"
"#;

const REPLY: &str = r#"
[command.reply]
program = "adapter"
"#;

const LOOK: &str = r#"
[command.look]
program   = "adapter"
read_only = true
"#;

/// Answers each call by its text. "unsure" is as when the service that it sends to never confirmed, "die" crashes it
/// before it answers, and "hang" gets no answer and puts the run id in its data.
const ADAPTER: &str = r#"#!/bin/sh
printf '{"put":["inbox","pid"],"value":%s}\n' "$$"
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed 's/.*"run":"\([^"]*\)".*/\1/')
  printf '%s\n' "$line" >> CALLS
  case "$line" in
    *'"text":"refuse"'*) printf '{"run":"%s","outcome":"refused","reason":"no such chat"}\n' "$id" ;;
    *'"text":"unsure"'*) printf '{"run":"%s","outcome":"unknown","reason":"Telegram did not confirm the send"}\n' "$id" ;;
    *'"text":"die"'*) exit 3 ;;
    *'"text":"hang"'*) printf '{"put":["inbox","hanging"],"value":"%s"}\n' "$id" ;;
    *) printf '{"run":"%s","outcome":"ok"}\n' "$id" ;;
  esac
done
"#;

#[test]
fn a_module_command_answers_ok_refused_or_unknown_and_never_runs_a_run_twice() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");
    push_desk(&w, &[REPLY]);

    let on_my_way = || reply(&app, "r-ok", "on my way");
    assert_eq!(on_my_way(), ended("ok", ""));
    assert_eq!(
        reply(&app, "r-refused", "refuse"),
        ended("refused", "no such chat")
    );
    assert_eq!(
        reply(&app, "r-unsure", "unsure"),
        ended("unknown", "Telegram did not confirm the send")
    );
    assert_eq!(on_my_way(), ended("ok", ""));
    assert_eq!(calls_of(&w, "r-ok"), 1, "calls of a repeated run");

    let args = json!({"module": "desk", "command": "reply", "args": r#"{"text": "hi"}"#});
    let ran: ModuleCommandRunResult = cli.run("module run", args);
    assert_eq!(ran.outcome, attn_protocol::ModuleCommandOutcome::Ok);
    assert!(!ran.run_id.is_empty(), "a run without an id of its own");

    let died = ended("unknown", "the program ended before it answered");
    assert_eq!(reply(&app, "r-die", "die"), died);
    w.advance(Duration::from_millis(250));
    assert_eq!(reply(&app, "r-die", "die"), died);
    assert_eq!(calls_of(&w, "r-die"), 1, "calls of a run that crashed");

    app.send(&run_of(&app, "reply", "r-hang", "hang"));
    await_put(&app, "hanging", |value| *value == json!("r-hang"));
    w.restart();
    let app = w.app();
    assert_eq!(
        reply(&app, "r-hang", "hang"),
        ended("unknown", "attn restarted while it ran")
    );
    assert_eq!(calls_of(&w, "r-hang"), 1, "calls of a run cut short");
}

#[test]
fn an_agent_and_the_person_each_run_every_command() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");
    register_sessions(&w, &cli, &[AGENT]);
    push_desk(&w, &[REPLY, LOOK]);

    for command in ["reply", "look"] {
        let shown = run(&app, command, &format!("person-{command}"), "hi");
        assert_eq!(shown, ended("ok", ""), "the person's {command}");
        let id = format!("agent-{command}");
        let ran = run_as_agent(&cli, command, &id);
        assert_eq!(
            ran.outcome,
            attn_protocol::ModuleCommandOutcome::Ok,
            "the agent's {command}: {ran:?}"
        );
        assert_eq!(calls_of(&w, &id), 1, "calls of the agent's {command}");
    }
}

#[test]
fn a_version_that_changes_only_commands_restarts_no_program() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");
    register_sessions(&w, &cli, &[AGENT]);
    push_desk(&w, &[REPLY]);
    await_put(&app, "pid", |_| true);
    let started = adapter_pid(&cli);

    let read_only_reply = format!("{REPLY}read_only = true\n");
    push_desk(&w, &[&read_only_reply, LOOK]);
    for command in ["reply", "look"] {
        let ran = run_as_agent(&cli, command, &format!("new-{command}"));
        assert_eq!(
            ran.outcome,
            attn_protocol::ModuleCommandOutcome::Ok,
            "{command} of the new version: {ran:?}"
        );
    }
    assert_eq!(adapter_pid(&cli), started, "the adapter's process");
}

#[test]
fn the_app_is_offered_the_titled_commands_that_run_without_arguments() {
    let mut w = World::new(&[]);
    let app = w.app();
    app.set("modules_enabled", "true");
    push_desk(
        &w,
        &[
            "[command.refresh]\ntitle = \"Refresh the notes\"\nprogram = \"adapter\"\nread_only = true\n",
            "[command.tidy]\ntitle = \"Tidy the notes\"\nprogram = \"adapter\"\nargs = { \"limit?\" = \"integer\" }\n",
            "[command.rename]\ntitle = \"Rename a note\"\nprogram = \"adapter\"\nargs = { to = \"string\" }\n",
            "[command.untitled]\nprogram = \"adapter\"\n",
        ],
    );
    let want = [("refresh", "Refresh the notes"), ("tidy", "Tidy the notes")];
    let pushed = app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "desk" && event.version == 1
    });
    let offered = pushed.commands.iter().map(|c| (&*c.name, &*c.title));
    assert_eq!(offered.collect::<Vec<_>>(), want, "after the push");

    let sent = w
        .app()
        .await_event("module_sources", |_: &ModuleSourcesEvent| true);
    let desk = sent.modules.iter().find(|module| module.module == "desk");
    let offered = desk.unwrap().commands.iter();
    let offered = offered.map(|c| (&*c.name, &*c.title));
    assert_eq!(offered.collect::<Vec<_>>(), want, "to an app that connects");
}

fn push_desk(w: &World, commands: &[&str]) {
    let calls = w.path("calls");
    let adapter = ADAPTER.replace("CALLS", calls.to_str().unwrap());
    let manifest = format!("{DESK}\n{}", commands.join("\n"));
    w.install_module("desk", &[("module.toml", &manifest), ("adapter", &adapter)]);
}

fn calls_of(w: &World, run: &str) -> usize {
    let calls = fs::read_to_string(w.path("calls")).unwrap();
    calls.matches(&format!(r#""run":"{run}""#)).count()
}

fn run_of(app: &App, command: &str, run_id: &str, text: &str) -> RunModuleCommandMessage {
    RunModuleCommandMessage {
        profile_id: app.selected_profile(),
        module: "desk".into(),
        command: command.into(),
        run_id: run_id.into(),
        args: Some([("text".to_owned(), json!(text))].into()),
        request_id: Some(Uuid::new_v4().to_string()),
        ..RunModuleCommandMessage::new()
    }
}

/// Runs the command from a screen, and gives the run's outcome and reason.
fn run(app: &App, command: &str, run_id: &str, text: &str) -> (String, String) {
    let request = run_of(app, command, run_id, text);
    let answer: RunModuleCommandResultEvent = app.request(
        &request,
        "run_module_command_result",
        |answer: &RunModuleCommandResultEvent| answer.request_id == request.request_id,
    );
    assert!(answer.success, "{command} {run_id}: {:?}", answer.error);
    let ran = answer.result.unwrap();
    (
        ran.outcome.as_str().to_owned(),
        ran.reason.unwrap_or_default(),
    )
}

fn reply(app: &App, run_id: &str, text: &str) -> (String, String) {
    run(app, "reply", run_id, text)
}

fn ended(outcome: &str, reason: &str) -> (String, String) {
    (outcome.into(), reason.into())
}

fn run_as_agent(cli: &Client, command: &str, run_id: &str) -> ModuleCommandRunResult {
    let args = json!({"module": "desk", "command": command, "run": run_id});
    cli.run_as(AGENT, "module run", args)
}

fn await_put(app: &App, name: &str, matches: impl Fn(&Value) -> bool) {
    app.await_event("module_data_changed", |event: &ModuleDataChangedEvent| {
        let mut changes = event.changes.iter();
        changes.any(|change| {
            change.path == ["inbox", name] && change.value.as_ref().is_some_and(&matches)
        })
    });
}

fn adapter_pid(cli: &Client) -> i64 {
    let listed: ModuleProgramsResult = cli.run("module programs", json!({"module": "desk"}));
    let [adapter] = &listed.programs[..] else {
        panic!("the module lists {:?}, want its adapter", listed.programs);
    };
    adapter.pid.expect("a running adapter")
}
