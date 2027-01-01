#![cfg(target_os = "linux")]
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;

use attn_protocol::{SessionID, SessionMemoryLimitResultMessage, SetSessionMemoryLimitMessage};
use attn_testworld::{App, CLAUDE, CODEX, World};

use crate::chat_processes::{make_fifo, read_pid, release_fifo};
use crate::session_ledger_profile::{create_profile, select_profile};
use crate::settings::accepted;

const ENABLED: &str = "agent_memory_limits_enabled";

const USERS: i32 = 200;
const AGENTS: i32 = 300;

fn end_order(pid: i64) -> i32 {
    let read = fs::read_to_string(format!("/proc/{pid}/oom_score_adj")).unwrap();
    read.trim().parse().unwrap()
}

fn starts_with(order: i32) {
    fs::write("/proc/self/oom_score_adj", order.to_string()).unwrap();
}

fn daemon(w: &World) -> i64 {
    let pid = fs::read_to_string(w.data().join("attn.pid")).unwrap();
    pid.trim().parse().unwrap()
}

fn turn(w: &World, app: &App, value: &str) {
    let applied = w.pause_at("agent-limits-applied");
    accepted(app, ENABLED, value);
    drop(applied.held());
    applied.disarm();
}

#[test]
fn without_a_user_manager_the_kernel_still_ends_programs_of_agents_before_the_users() {
    starts_with(USERS);
    let no_bus = ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/bus");
    let mut w = World::with_env(&[CODEX], &[no_bus]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    let (ready, release) = (w.path("ready"), w.path("release"));
    make_fifo(&ready);
    make_fifo(&release);
    let pid = read_pid(ready.clone());
    let (ready, waits) = (ready.display(), release.display());
    app.say_to_chat(
        &chat,
        &format!("run printf '%s\\n' \"$$\" > '{ready}'; read _ < '{waits}'"),
    );
    let program = pid.join().unwrap();
    w.settle();
    assert_eq!(end_order(program), USERS, "while the feature is off");

    turn(&w, &app, "true");
    assert_eq!(end_order(program), AGENTS, "once it is on");

    starts_with(AGENTS);
    w.restart();
    starts_with(USERS);
    assert_eq!(
        end_order(daemon(&w)),
        USERS,
        "once an agent started attn again"
    );

    let app = w.app();
    turn(&w, &app, "false");
    assert_eq!(end_order(program), USERS, "once it is off again");
    release_fifo(&release);
}

fn takes_back(app: &App, session: &str) -> SessionMemoryLimitResultMessage {
    app.request(
        &SetSessionMemoryLimitMessage {
            request_id: "back".into(),
            session_id: SessionID::new(session),
            ..SetSessionMemoryLimitMessage::new()
        },
        "session_memory_limit_result",
        |answer: &SessionMemoryLimitResultMessage| answer.request_id == "back",
    )
}

#[test]
fn only_its_own_profile_changes_an_agents_memory_limit() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let agent = w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let other = create_profile(&app, "Other");
    let other_app = w.app();
    select_profile(&other_app, other.id.as_str());

    let refused = takes_back(&other_app, &agent);
    assert!(!refused.success && refused.error.is_some(), "{refused:?}");
    let taken = takes_back(&app, &agent);
    assert!(taken.success, "{taken:?}");
}
