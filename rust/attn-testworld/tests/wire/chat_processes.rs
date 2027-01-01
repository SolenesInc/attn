#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::ffi::CString;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

use attn_machine::machinevitals::PROCESS_WINDOW_TIMER;
use attn_protocol::{
    MachineProcess, MachineProcessGroup, MachineProcesses, MachineProcessesMessage,
    MachineProcessesResultMessage, ProfileActionResultMessage, ProfileCreateMessage, ProfileID,
    ProfileSelectMessage, Session,
};
use attn_testworld::{App, CODEX, World};

use crate::attnx_server::{told, with_server};
use crate::connections::idle_attnx_chat;
use serde::Serialize;

const HANG_GUARD: Duration = Duration::from_secs(20);

fn works(session: &Session) -> bool {
    session.state == attn_protocol::SessionState::Working
}

fn rests(session: &Session) -> bool {
    session.state == attn_protocol::SessionState::Idle
}

pub fn make_fifo(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let named = CString::new(path.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(named.as_ptr(), 0o600) }, 0);
}

pub fn read_pid(fifo: PathBuf) -> thread::JoinHandle<i64> {
    thread::spawn(move || {
        let (tx, rx) = channel();
        thread::spawn(move || {
            let file = OpenOptions::new().read(true).open(&fifo).unwrap();
            let mut line = String::new();
            BufReader::new(file).read_line(&mut line).unwrap();
            let _ = tx.send(line.trim().parse::<i64>().unwrap());
        });
        rx.recv_timeout(HANG_GUARD)
            .expect("the chat agent's child did not report its pid")
    })
}

pub fn release_fifo(fifo: &Path) {
    let path = fifo.to_path_buf();
    let (tx, rx) = channel();
    thread::spawn(move || {
        let file = OpenOptions::new().write(true).open(&path).unwrap();
        drop(file);
        let _ = tx.send(());
    });
    rx.recv_timeout(HANG_GUARD)
        .expect("nobody waited on the release fifo");
}

fn list_processes(w: &World, app: &App, request: &str, cold: bool) -> MachineProcesses {
    let armings = w.clock_armings();
    let asked = MachineProcessesMessage {
        request_id: Some(request.into()),
        sort: attn_protocol::MachineProcessSort::Memory,
        limit: 100_000,
        ..MachineProcessesMessage::new()
    };
    app.send(&asked);
    if cold {
        w.fire_when_armed(PROCESS_WINDOW_TIMER, armings);
    }
    let result: MachineProcessesResultMessage = app.await_event(
        "machine_processes_result",
        |m: &MachineProcessesResultMessage| m.request_id == request,
    );
    assert!(result.success, "machine_processes: {:?}", result.error);
    result.processes.expect("machine_processes returned none")
}

fn group_of(
    processes: &MachineProcesses,
    pid: i64,
) -> Option<(&MachineProcessGroup, &MachineProcess)> {
    for group in &processes.groups {
        for process in &group.processes {
            if process.pid == pid {
                return Some((group, process));
            }
        }
    }
    None
}

fn group_matching(
    processes: &MachineProcesses,
    matches: impl Fn(&MachineProcess) -> bool,
) -> Option<(&MachineProcessGroup, &MachineProcess)> {
    for group in &processes.groups {
        for process in &group.processes {
            if matches(process) {
                return Some((group, process));
            }
        }
    }
    None
}

fn select_profile(app: &App, profile_id: &str, request: &str) {
    let select = ProfileSelectMessage {
        profile_id: ProfileID::new(profile_id),
        request_id: request.into(),
        ..ProfileSelectMessage::default()
    };
    acted(app, &select, request);
}

fn move_to_a_new_profile(app: &App) {
    let create = ProfileCreateMessage {
        name: "Side".into(),
        request_id: "create-side".into(),
        ..ProfileCreateMessage::default()
    };
    let created = acted(app, &create, "create-side").profile.unwrap().id;
    select_profile(app, created.as_str(), "select-side");
}

fn acted(app: &App, command: &impl Serialize, request: &str) -> ProfileActionResultMessage {
    let result = |told: &ProfileActionResultMessage| told.request_id == request;
    let told = app.request(command, "profile_action_result", result);
    assert!(told.success, "{request}: {:?}", told.error);
    told
}

#[test]
fn a_chat_agents_processes_belong_to_its_session_across_a_daemon_restart_and_hide_from_other_profiles()
 {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let main_profile = app.selected_profile();
    let chat = w.codex_chat(&app);

    let ready = w.path("chat-proc-ready");
    let release = w.path("chat-proc-release");
    make_fifo(&ready);
    make_fifo(&release);
    let pid_reader = read_pid(ready.clone());

    app.say_to_chat(
        &chat,
        &format!(
            "run printf '%s\\n' \"$$\" > '{}'; read _ < '{}'",
            ready.display(),
            release.display()
        ),
    );
    let working = app.await_session(&chat, works);
    let child_pid = pid_reader.join().unwrap();

    let data_dir = w.data().display().to_string();
    let is_our_harness_host =
        |p: &MachineProcess| p.command.contains("--harness-host") && p.command.contains(&data_dir);

    let listed = list_processes(&w, &app, "ps-before", true);
    let (group, _) = group_of(&listed, child_pid)
        .unwrap_or_else(|| panic!("child pid {child_pid} missing from {listed:?}"));
    let owner = group.owner.as_ref().expect("chat child has an owner");
    assert_eq!(
        owner.kind,
        attn_protocol::MachineProcessOwnerKind::Session,
        "chat child owner: {owner:?}"
    );
    assert_eq!(owner.id.as_deref(), Some(chat.as_str()));
    assert!(
        group.count >= 2,
        "chat group should include both agent and child: {group:?}"
    );

    let (host_group, _) = group_matching(&listed, is_our_harness_host)
        .unwrap_or_else(|| panic!("harness-host missing from {listed:?}"));
    let host_owner = host_group
        .owner
        .as_ref()
        .expect("harness-host has an owner");
    assert_eq!(
        host_owner.kind,
        attn_protocol::MachineProcessOwnerKind::Attn,
        "harness-host owner: {host_owner:?}"
    );

    let other = w.app();
    move_to_a_new_profile(&other);
    let hidden = list_processes(&w, &other, "ps-other-profile", false);
    let (hidden_group, _) = group_of(&hidden, child_pid)
        .unwrap_or_else(|| panic!("child pid {child_pid} missing for other profile: {hidden:?}"));
    let hidden_owner = hidden_group
        .owner
        .as_ref()
        .expect("foreign chat child merges into attn");
    assert_eq!(
        hidden_owner.kind,
        attn_protocol::MachineProcessOwnerKind::Attn,
        "foreign profile must not see another profile's chat session: {hidden_owner:?}"
    );
    assert!(
        hidden
            .groups
            .iter()
            .all(|g| g.owner.as_ref().and_then(|o| o.id.as_deref()) != Some(chat.as_str())),
        "chat session leaked to foreign profile: {hidden:?}"
    );

    drop(other);
    drop(app);
    w.restart();
    let app = w.app();
    select_profile(&app, &main_profile, "select-main");
    app.await_shown(&chat, works);
    w.settle();

    let after = list_processes(&w, &app, "ps-after-restart", true);
    let (after_group, _) = group_of(&after, child_pid)
        .unwrap_or_else(|| panic!("child pid {child_pid} missing after restart: {after:?}"));
    let after_owner = after_group
        .owner
        .as_ref()
        .expect("chat child still has an owner after restart");
    assert_eq!(
        after_owner.kind,
        attn_protocol::MachineProcessOwnerKind::Session,
        "chat child owner after restart: {after_owner:?}"
    );
    assert_eq!(after_owner.id.as_deref(), Some(chat.as_str()));
    assert!(
        after_group.count >= 2,
        "chat group after restart should include both agent and child: {after_group:?}"
    );

    let (after_host_group, _) = group_matching(&after, is_our_harness_host)
        .unwrap_or_else(|| panic!("harness-host missing after restart: {after:?}"));
    let after_host_owner = after_host_group
        .owner
        .as_ref()
        .expect("harness-host still has an owner after restart");
    assert_eq!(
        after_host_owner.kind,
        attn_protocol::MachineProcessOwnerKind::Attn,
        "harness-host owner after restart: {after_host_owner:?}"
    );

    release_fifo(&release);
    app.await_state_after(&working, rests);
}

#[test]
fn a_chat_on_the_shared_attnx_server_starts_no_harness_host() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    told(&app, &idle_attnx_chat(&w, &app), "hello", "Fine.");

    let listed = list_processes(&w, &app, "ps-shared-server", true);
    let data_dir = w.data().display().to_string();
    let runs = |argument: &str| {
        let is_it =
            |p: &MachineProcess| p.command.contains(argument) && p.command.contains(&data_dir);
        group_matching(&listed, is_it).is_some()
    };
    assert!(runs(" serve --socket "), "{listed:?}");
    assert!(!runs("--harness-host"), "{listed:?}");
}
