#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::time::Duration;

use attn_protocol::{
    AutomationApplyMessage, AutomationDefinitionSummary, AutomationRunSummary, AutomationRunsResult,
};
use attn_testworld::{CLAUDE, Client, World, queried_session};
use serde_json::json;

fn definition(w: &World, launch: &str) -> String {
    format!(
        "api_version: attn.dev/automations/v1alpha1
name: Sweep
trigger: {{type: scheduled, schedule: {{cron: '* * * * *', time_zone: UTC}}, continuity: singleton, catch_up: latest}}
prompt: Sweep.
launch: {launch}
location: {{type: directory, path: '{}'}}
",
        w.path("shop").display()
    )
}

fn next_run(w: &World, cli: &Client, id: i64) -> AutomationRunSummary {
    w.advance(Duration::from_secs(60));
    let listed: AutomationRunsResult = cli.run("automation runs", json!({"id": id}));
    listed.runs.into_iter().next().expect("a run")
}

#[test]
fn an_edit_cut_off_by_a_stop_gives_the_thread_a_new_agent_on_the_same_seed() {
    let mut w = World::new(&[CLAUDE]);
    fs::create_dir_all(w.path("shop")).unwrap();
    let cli = w.client();
    let before = definition(&w, "{driver: claude}");
    let made: AutomationDefinitionSummary =
        cli.run("automation apply", json!({"definition": before}));
    let first = next_run(&w, &cli, made.id);
    let old = first.session_id.clone().expect("a session");
    let agent = w.launched(old.as_str());
    agent.prompted();
    agent.reply("Swept. <!-- attn:state=idle -->");

    w.restart_crashing_at("automation-definition-saved");
    let app = w.app();
    let after = definition(&w, "{driver: claude, effort: high}");
    app.send(&AutomationApplyMessage {
        definition_yaml: format!("id: {}\n{after}", made.id),
        ..AutomationApplyMessage::new()
    });
    w.await_crash();
    w.start();

    let next = next_run(&w, &cli, made.id);
    assert_eq!(next.last_error, None);
    assert_eq!(next.seed_id, first.seed_id);
    let new = next.session_id.expect("a session");
    assert_ne!(new, old, "the run went to the agent with the old contract");
    assert!(w.launched(new.as_str()).prompted().contains("Sweep."));
    let replaced = queried_session(&cli, old.as_str()).automation;
    assert_eq!(replaced.and_then(|shown| shown.superseded), Some(true));

    let later = next_run(&w, &cli, made.id);
    assert_eq!((later.last_error, later.seed_id), (None, first.seed_id));
    assert_eq!(later.session_id, Some(new));
}
