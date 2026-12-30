#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::time::Duration;

use attn_protocol::{AutomationCommandRun, AutomationDefinitionSummary};
use attn_protocol::{
    AutomationDeleteResult, AutomationListResult, AutomationOutputGetMessage,
    AutomationOutputResult, AutomationOutputResultMessage, AutomationRunStopMessage,
    AutomationRunStopResultMessage, AutomationRunSummary, AutomationRunsResult,
    AutomationShowResult, AutomationsChangedMessage,
};
use attn_test_programs::write_program;
use attn_testworld::{App, Client, World};
use serde_json::json;

const CHANGED: &str = "automations_changed";

const HOUR: Duration = Duration::from_secs(60 * 60);

const HOURLY: &str =
    "{type: scheduled, schedule: {cron: \"@hourly\", time_zone: UTC}, catch_up: latest}";

const EVERY_MINUTE: &str =
    "{type: scheduled, schedule: {cron: \"* * * * *\", time_zone: UTC}, catch_up: latest}";

const MANUAL: &str = "{type: manual}";

fn definition(dir: &Path, trigger: &str, run: &str) -> String {
    json!({
        "api_version": "attn.dev/automations/v1alpha1",
        "name": "Tidy up",
        "command": {"run": run, "time_limit": "10m"},
        "location": {"type": "directory", "path": dir},
    })
    .to_string()
    .replacen('{', &format!("{{\"trigger\": {trigger}, "), 1)
}

fn apply(w: &World, cli: &Client, trigger: &str, run: &str) -> AutomationDefinitionSummary {
    let dir = w.path("work");
    fs::create_dir_all(&dir).unwrap();
    let text = definition(&dir, trigger, run);
    cli.run("automation apply", json!({"definition": text}))
}

fn runs(cli: &Client, id: i64) -> Vec<AutomationRunSummary> {
    let listed: AutomationRunsResult = cli.run("automation runs", json!({"id": id}));
    listed.runs
}

fn output(cli: &Client, id: i64) -> String {
    let read: AutomationOutputResult = cli.run("automation output", json!({"id": id}));
    read.output
}

fn of(run: &AutomationRunSummary) -> &AutomationCommandRun {
    run.command.as_ref().expect("a run of a command")
}

fn ended(app: &App, cli: &Client, id: i64) -> AutomationRunSummary {
    loop {
        let newest = runs(cli, id).into_iter().next();
        if let Some(run) = newest.filter(|run| !of(run).running) {
            return run;
        }
        app.await_event(CHANGED, |changed: &AutomationsChangedMessage| {
            changed.definition_ids.contains(&id)
        });
    }
}

fn start(cli: &Client, id: i64) -> AutomationRunSummary {
    cli.run("automation run", json!({"id": id}))
}

/// Gives the user a login shell that sets TOOLS, by both ways in which attn finds the shell.
fn set_tools_in_the_login_shell(w: &World) {
    let programs = w.path("../data/bin");
    let shell = programs.join("login-shell");
    let sets = "[ \"$1\" = -l ] && shift && export TOOLS=from-the-login-shell\nexec /bin/sh \"$@\"";
    let names = format!("echo 'UserShell: {}'", shell.display());
    for (program, lines) in [(shell, sets), (programs.join("dscl"), &names)] {
        let _ = fs::remove_file(&program);
        write_program(&program, format!("#!/bin/sh\n{lines}\n"), 0o755);
    }
}

/// Lines that write their process id into `started` through a pipe that the test reads, and then wait.
fn waits_after_telling(w: &World) -> String {
    let pipe = w.path("started");
    fs::create_dir_all(pipe.parent().unwrap()).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    format!("echo begun\necho $$ > '{}'\nsleep 600\n", pipe.display())
}

fn told_pid(w: &World) -> String {
    let told = fs::read_to_string(w.path("started")).unwrap();
    told.trim().to_string()
}

fn lives(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .output()
        .unwrap()
        .status
        .success()
}

#[test]
fn a_command_has_the_environment_of_the_users_login_shell() {
    let mut w = World::new(&[]);
    fs::create_dir_all(w.path("")).unwrap();
    w.stop();
    set_tools_in_the_login_shell(&w);
    w.start();
    let (app, cli) = (w.app(), w.client());
    let made = apply(&w, &cli, MANUAL, "echo \"tools $TOOLS\"");
    start(&cli, made.id);
    ended(&app, &cli, made.id);
    assert_eq!(output(&cli, made.id), "tools from-the-login-shell\n");
}

#[test]
fn a_command_runs_without_an_agent_and_only_its_own_reader_shows_what_it_printed() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    let made = apply(&w, &cli, MANUAL, "pwd\necho hunter2\necho oops >&2");
    assert_eq!(made.changed_by.as_ref().unwrap().name, "the user");

    start(&cli, made.id);
    let run = ended(&app, &cli, made.id);
    assert_eq!((&*run.state, of(&run).exit_code), ("delivered", Some(0)));
    assert_eq!((run.seed_id.as_deref(), &run.session_id), (None, &None));
    assert!(of(&run).started_at.is_some() && of(&run).ended_at.is_some());
    assert!(cli.query().is_empty(), "a command started a session");
    let printed = output(&cli, made.id);
    assert!(printed.ends_with("work\nhunter2\noops\n"), "{printed}");

    let shown = serde_json::to_string(&runs(&cli, made.id)).unwrap();
    let log = fs::read_to_string(w.data().join("daemon.log")).unwrap();
    for (place, text) in [("the runs", &shown), ("the log", &log)] {
        let text = text.replace("echo hunter2", "");
        assert!(!text.contains("hunter2"), "{place} hold the output");
    }
    let kept = w.data().join("automation/runs");
    let file = kept.join(format!("{}.output", run.id));
    let mode = fs::metadata(file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_command_that_asks_a_question_fails_and_says_why() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    let made = apply(&w, &cli, MANUAL, "echo Password:\nread answer\necho never");
    start(&cli, made.id);
    let run = ended(&app, &cli, made.id);
    assert_eq!((&*run.state, of(&run).exit_code), ("failed", Some(1)));
    assert_eq!(run.last_error.as_deref(), Some("exit 1"));
    let printed = output(&cli, made.id);
    assert!(
        printed.starts_with("Password:\n[attn: exit 1."),
        "{printed}"
    );
    assert!(printed.contains("no terminal and no input"), "{printed}");
}

#[test]
fn a_command_that_runs_keeps_out_a_second_one_until_the_app_stops_it() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    let lines = waits_after_telling(&w);
    let made = apply(&w, &cli, EVERY_MINUTE, &lines);
    let first = start(&cli, made.id);
    let pid = told_pid(&w);

    let refusal = cli
        .refusal("automation run", json!({"id": made.id}))
        .message;
    assert!(refusal.contains("attn automation stop"), "{refusal}");
    w.advance(Duration::from_secs(3 * 60));
    assert_eq!(runs(&cli, made.id).len(), 1, "a due time started a second");
    let reading = AutomationOutputGetMessage {
        definition_id: made.id,
        run_id: first.id.clone(),
        ..AutomationOutputGetMessage::new()
    };
    let read: AutomationOutputResultMessage =
        app.request(&reading, "automation_output_result", |_| true);
    assert_eq!(read.output.as_deref(), Some("begun\n"));
    assert!(of(read.run.as_ref().unwrap()).running);

    let stopping = AutomationRunStopMessage {
        definition_id: made.id,
        ..AutomationRunStopMessage::new()
    };
    let stopped: AutomationRunStopResultMessage =
        app.request(&stopping, "automation_run_stop_result", |_| true);
    let run = stopped.run.unwrap();
    assert_eq!((&run.id, &*run.state), (&first.id, "cancelled"));
    assert!(!lives(&pid), "the stopped command lives on");
    assert!(output(&cli, made.id).contains("[attn: stopped on request]"));
    let refusal = cli
        .refusal("automation stop", json!({"id": made.id}))
        .message;
    assert!(refusal.contains("runs no command now"), "{refusal}");
}

#[test]
fn a_command_past_its_time_limit_fails() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    let lines = waits_after_telling(&w);
    let made = apply(&w, &cli, MANUAL, &lines);
    start(&cli, made.id);
    let pid = told_pid(&w);
    w.advance(Duration::from_secs(9 * 60));
    assert!(lives(&pid), "the command ended before its limit");
    w.advance(Duration::from_secs(60));
    let run = ended(&app, &cli, made.id);
    assert_eq!(
        run.last_error.as_deref(),
        Some("ended at its time limit of 10m")
    );
    assert_eq!((&*run.state, of(&run).exit_code), ("failed", None));
    assert!(!lives(&pid), "the command lives on past its limit");
}

#[test]
fn a_command_that_a_restart_cut_off_fails_and_is_not_started_again() {
    let mut w = World::new(&[]);
    let cli = w.client();
    let made = apply(&w, &cli, MANUAL, &waits_after_telling(&w));
    let first = start(&cli, made.id);
    let pid = told_pid(&w);
    w.restart();
    let app = w.app();
    let run = ended(&app, &cli, made.id);
    assert_eq!((&run.id, &*run.state), (&first.id, "failed"));
    let error = run.last_error.unwrap_or_default();
    assert!(error.contains("quit or restarted"), "{error}");
    assert!(!lives(&pid), "the command outlived the daemon");
    assert_eq!(runs(&cli, made.id).len(), 1);
}

#[test]
fn times_missed_while_attn_was_away_start_the_command_once() {
    let mut w = World::new(&[]);
    let cli = w.client();
    let made = apply(&w, &cli, HOURLY, "echo ran >> times");
    w.stop();
    w.advance(3 * HOUR);
    w.start();
    let app = w.app();
    w.advance(Duration::from_secs(60));
    let run = ended(&app, &cli, made.id);
    w.settle();
    assert_eq!(&*run.state, "delivered");
    assert_eq!(runs(&cli, made.id).len(), 1);
    assert_eq!(fs::read_to_string(w.path("work/times")).unwrap(), "ran\n");
}

#[test]
fn deleting_an_automation_ends_its_command() {
    let w = World::new(&[]);
    let cli = w.client();
    let made = apply(&w, &cli, MANUAL, &waits_after_telling(&w));
    start(&cli, made.id);
    let pid = told_pid(&w);
    let _: AutomationDeleteResult = cli.run("automation delete", json!({"id": made.id}));
    assert!(!lives(&pid), "the command outlived its automation");
    let left: AutomationListResult = cli.run("automation list", json!({}));
    assert!(left.definitions.is_empty());
}

#[test]
fn a_command_goes_on_when_its_automation_is_turned_off() {
    let mut w = World::new(&[]);
    let app = w.app();
    let cli = w.client();
    let made = apply(&w, &cli, HOURLY, &waits_after_telling(&w));
    start(&cli, made.id);
    let pid = told_pid(&w);
    let _: serde_json::Value = cli.run("automation disable", json!({"id": made.id}));
    assert!(lives(&pid), "turning the automation off ended its command");
    let _: AutomationRunSummary = cli.run("automation stop", json!({"id": made.id}));
    assert_eq!(&*ended(&app, &cli, made.id).state, "cancelled");
    let shown: AutomationShowResult = cli.run("automation show", json!({"id": made.id}));
    assert!(
        shown.spec_yaml.contains("time_limit: 10m"),
        "{}",
        shown.spec_yaml
    );
}
