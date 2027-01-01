#![expect(
    clippy::disallowed_methods,
    reason = "test code creates directories and executable shims directly"
)]

use std::fs;

use attn_protocol::{
    AutomationDefinitionSummary, AutomationRunSummary, HomeMoveMessage, HomeMoveProgressMessage,
    HomeMoveResultMessage,
};
use attn_test_programs::write_program;
use attn_testworld::{CLAUDE, World};
use serde_json::json;
use uuid::Uuid;

pub(super) fn install_move_check_shims(machine: &World) {
    let bin = machine.data().join("bin");
    for (name, body) in [
        ("gh", "#!/bin/sh\nexit 0\n"),
        ("loginctl", "#!/bin/sh\necho yes\n"),
        ("systemctl", "#!/bin/sh\nexit 0\n"),
        ("ssh", "#!/bin/sh\nexit 0\n"),
    ] {
        write_program(bin.join(name), body, 0o755);
    }
}

#[test]
fn a_move_wrap_up_sees_a_finish_even_when_the_session_works_again() {
    let mut home = World::new(&[CLAUDE]);
    let mut outpost = World::new(&[]);
    install_move_check_shims(&outpost);

    let app = home.app();
    let paired = home.pair_outpost(&app, "outpost", &outpost);

    let work = home.path("work");
    fs::create_dir_all(&work).unwrap();
    let cli = home.client();
    let definition = format!(
        "api_version: attn.dev/automations/v1alpha1
name: Check
trigger: {{type: manual}}
prompt: Check the repo.
launch: {{driver: claude}}
location: {{type: directory, path: '{}'}}
",
        work.display()
    );
    let applied: AutomationDefinitionSummary =
        cli.run("automation apply", json!({"definition": definition}));
    let started: AutomationRunSummary =
        cli.run("automation run", json!({"id": applied.id, "wait": false}));
    let worker_id = started.session_id.expect("automation session id");
    let worker = home.launched(worker_id.as_str());
    worker.prompted();
    app.await_session(worker_id.as_str(), |s| {
        s.state == attn_protocol::SessionState::Working
    });
    let _ = app.terminal(worker_id.as_str());

    let blocker_id = home.spawn(&app, CLAUDE, &home.path("blocker"), |_| {});
    let blocker = home.launched(&blocker_id);
    app.await_session(&blocker_id, |s| {
        s.state == attn_protocol::SessionState::Idle
    });

    let move_req = Uuid::new_v4().to_string();
    app.send(&HomeMoveMessage {
        machine: "outpost".into(),
        via: Some("oldhome".into()),
        request_id: Some(move_req.clone()),
        ..HomeMoveMessage::new()
    });
    app.await_event("home_move_progress", |m: &HomeMoveProgressMessage| {
        m.request_id == move_req
            && m.waiting.iter().flatten().any(|a| {
                a.session_id == worker_id && a.state == attn_protocol::HomeMoveAgentState::Running
            })
    });

    paired.disconnect(&app, &mut outpost);

    let pause_bus = home.pause_at("monitor-view-reacting:idle");
    blocker.exit(1);
    let held_bus = pause_bus.held();

    let pause_worker_finish = home.pause_at("monitor-view-reacting:waiting_input");
    worker.reply("Finished. <!-- attn:state=waiting_input -->");
    pause_worker_finish.held().release();

    let pause_worker_second = home.pause_at("monitor-view-reacting:working");
    app.type_line(worker_id.as_str(), "start a second turn");
    let held_second = pause_worker_second.held();

    held_bus.release();
    held_second.release();
    worker.prompted();

    let result: HomeMoveResultMessage = app
        .await_event("home_move_result", |m: &HomeMoveResultMessage| {
            m.request_id == move_req
        });
    let moved = result.home_move.expect("home move summary");
    let worker_agent = moved
        .agents
        .iter()
        .flatten()
        .find(|a| a.session_id == worker_id)
        .expect("automation agent in move result");
    assert_eq!(
        worker_agent.state,
        attn_protocol::HomeMoveAgentState::Finished,
        "{moved:?}"
    );
}
