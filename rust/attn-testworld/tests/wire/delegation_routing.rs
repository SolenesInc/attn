#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use attn_protocol::{
    AddOutpostMessage, CommandErrorMessage, DelegateAssignment, DelegateMessage,
    DelegateResultMessage, DelegationRoute, OutpostsUpdatedMessage, RemoveOutpostMessage,
    RoutingResultMessage, SetMachineGroupsMessage, SetSessionRoutingMessage, SetSettingMessage,
    SettingsUpdatedMessage,
};
use attn_test_programs::write_program;
use attn_testworld::{App, World};

const SHOP: &str = "forge.test/acme/shop";

fn clone_of_shop(w: &World) -> PathBuf {
    let clone = w.path("projects/shop");
    fs::create_dir_all(&clone).unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &[
            "-c",
            "user.name=wire",
            "-c",
            "user.email=wire@forge.test",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Open the shop",
        ],
        &[
            "remote",
            "add",
            "origin",
            "https://forge.test/acme/shop.git",
        ],
    ] {
        assert!(
            Command::new("git")
                .args(args)
                .current_dir(&clone)
                .status()
                .unwrap()
                .success()
        );
    }
    clone
}

/// Adds a machine that no ssh reaches, and answers its id.
fn add_unreachable(w: &World, app: &App, name: &str) -> String {
    let ssh = w.data().join("bin/ssh");
    write_program(
        &ssh,
        "#!/bin/sh\necho no route to host >&2\nexit 255\n",
        0o755,
    );
    app.send(&AddOutpostMessage {
        name: name.into(),
        destination: name.into(),
        ..AddOutpostMessage::new()
    });
    let listed = app.await_event("outposts_updated", |m: &OutpostsUpdatedMessage| {
        m.outposts.iter().any(|outpost| outpost.name == name)
    });
    listed.outposts[0].id.clone()
}

fn remove(app: &App, id: &str) {
    app.send(&RemoveOutpostMessage {
        id: id.into(),
        ..RemoveOutpostMessage::new()
    });
    app.await_event("command_error", |m: &CommandErrorMessage| {
        m.cmd.as_deref() == Some("remove_outpost") && m.error.contains("removed far from this home")
    });
}

/// Puts the home in the groups, and answers why that was refused, if it was.
fn group_home(app: &App, groups: &[&str]) -> Option<String> {
    let request = format!("group-{}", groups.join("-"));
    let grouping = SetMachineGroupsMessage {
        request_id: request.clone(),
        machine: "home".into(),
        groups: groups.iter().map(|group| (*group).into()).collect(),
        ..SetMachineGroupsMessage::new()
    };
    let grouped: RoutingResultMessage = app.request(
        &grouping,
        "routing_result",
        |told: &RoutingResultMessage| told.request_id == request,
    );
    (!grouped.success).then(|| grouped.error.unwrap_or_default())
}

#[test]
fn a_machines_groups_are_shown_and_name_a_routing_until_cleared() {
    let mut w = World::new(&[]);
    let app = w.app();
    for name in ["auto", "here", "home"] {
        let refused = group_home(&app, &[name]).unwrap_or_default();
        assert!(refused.contains("reserved"), "a group {name}: {refused:?}");
    }

    assert_eq!(group_home(&app, &["fast", "Fast", "gpu"]), None);
    app.await_event("outposts_updated", |m: &OutpostsUpdatedMessage| {
        m.home_groups.clone().unwrap_or_default() == ["fast", "gpu"]
    });
    let later = w.app().initial.home_groups.clone();
    assert_eq!(later.unwrap_or_default(), ["fast", "gpu"]);
    app.set("delegation.routing", "gpu");

    app.take_events::<OutpostsUpdatedMessage>("outposts_updated");
    assert_eq!(group_home(&app, &[]), None);
    app.await_event("outposts_updated", |m: &OutpostsUpdatedMessage| {
        m.home_groups.iter().flatten().next().is_none()
    });
    let again = SetSettingMessage {
        request_id: Some("gone".into()),
        key: "delegation.routing".into(),
        value: "gpu".into(),
        ..SetSettingMessage::new()
    };
    let refused: SettingsUpdatedMessage = app.request(
        &again,
        "settings_updated",
        |told: &SettingsUpdatedMessage| told.request_id.as_deref() == Some("gone"),
    );
    let why = refused.error.unwrap_or_default();
    assert!(
        why.contains("\"gpu\" is not a machine or group. Machines: "),
        "{why}"
    );
}

fn route(app: &App, session: &str, routing: &str) {
    let request = format!("route-{routing}");
    let routed: RoutingResultMessage = app.request(
        &SetSessionRoutingMessage {
            request_id: request.clone(),
            session_id: attn_protocol::SessionID::new(session),
            routing: Some(routing.into()),
            ..SetSessionRoutingMessage::new()
        },
        "routing_result",
        |told: &RoutingResultMessage| told.request_id == request,
    );
    assert!(routed.success, "{:?}", routed.error);
    app.await_session(session, |shown| {
        shown
            .delegates_to
            .as_ref()
            .is_some_and(|to| to.routing == routing)
    });
}

/// Has the agent delegate without naming a machine, and answers how that was routed.
fn delegated_from(w: &World, app: &App, agent: &str) -> DelegationRoute {
    let folder = w.path("work/notes");
    fs::create_dir_all(&folder).unwrap();
    let asked = DelegateMessage {
        request_id: "tidy".into(),
        assignment: DelegateAssignment {
            kind: attn_protocol::DelegateAssignmentKind::New,
            brief: Some("Tidy the notes".into()),
            ..DelegateAssignment::default()
        },
        agent: Some("claude".into()),
        model: Some("default".into()),
        cwd: folder.to_str().unwrap().into(),
        source_session_id: Some(attn_protocol::SessionID::new(agent)),
        ..DelegateMessage::new()
    };
    let told: DelegateResultMessage =
        app.request(&asked, "delegate_result", |told: &DelegateResultMessage| {
            told.request_id.as_deref() == Some("tidy")
        });
    assert!(told.success, "{:?}", told.error);
    told.result.unwrap().routing.unwrap()
}

fn assert_work_stays_home(w: &World, app: &App, agent: &str, clone: &Path) {
    app.await_session(agent, |shown| shown.delegates_to.is_none());
    let route = delegated_from(w, app, agent);
    assert_eq!(
        (&*route.routing, &route.from),
        ("here", &attn_protocol::DelegationRouteSource::Setting)
    );
    w.spawn(app, "shell", clone, |start| {
        start.cwd = String::new();
        start.repository = Some(SHOP.into());
    });
}

#[test]
fn work_that_was_sent_to_a_machine_stays_home_once_the_machine_is_removed() {
    let mut w = World::new(&["claude"]);
    let app = w.app();
    let clone = clone_of_shop(&w);
    app.set(
        "projects_directory",
        clone.parent().unwrap().to_str().unwrap(),
    );
    let agent = w.spawn(&app, "claude", &w.path("work/agent"), |_| {});
    w.launched(&agent);
    let far = add_unreachable(&w, &app, "far");
    app.set("delegation.routing", "far");
    route(&app, &agent, "far");

    remove(&app, &far);
    assert_work_stays_home(&w, &app, &agent, &clone);
}

#[test]
fn work_that_was_sent_to_a_group_stays_home_once_the_group_has_no_machine() {
    let mut w = World::new(&["claude"]);
    let app = w.app();
    let clone = clone_of_shop(&w);
    app.set(
        "projects_directory",
        clone.parent().unwrap().to_str().unwrap(),
    );
    let agent = w.spawn(&app, "claude", &w.path("work/agent"), |_| {});
    w.launched(&agent);
    assert_eq!(group_home(&app, &["fast"]), None);
    app.set("delegation.routing", "fast");
    route(&app, &agent, "fast");

    assert_eq!(group_home(&app, &[]), None);
    assert_work_stays_home(&w, &app, &agent, &clone);
}
