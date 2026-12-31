use attn_protocol::{InitialStateMessage, UpdateChangedMessage, UpdateOutpostProgress, UpdateRun};
use attn_testkit::{Daemon, Target, World};
use serde_json::json;

use super::{accepting, click, named, open};

const RELEASE_APP: &[(&str, &str)] = &[
    ("update_install_kind", "release_app"),
    ("update_current_version", "0.13.0"),
    ("update_current_commit", "abcdef1234567"),
    ("update_available_version", "0.14.0"),
];

fn run(phase: &str) -> UpdateRun {
    UpdateRun {
        id: "run-1".into(),
        install_kind: "release_app".into(),
        log_path: "/tmp/run-1.log".into(),
        phase: attn_protocol::UpdatePhase::from_wire(phase),
        ..UpdateRun::default()
    }
}

fn on_updates(world: &mut World) {
    open(world);
    click(world, "settings.nav.updates");
}

fn fact(world: &World, key: &str) -> String {
    named(world, &format!("settings.updates.{key}")).unwrap_or_default()
}

/// The Update attn button's name, and whether it is disabled.
fn action(world: &World) -> Option<(String, bool)> {
    world
        .screen()
        .find(Target::key("settings.updates.start"))
        .map(|n| (n.name.clone().unwrap_or_default(), n.is("disabled")))
}

#[test]
fn update_attn_starts_one_run_and_offers_again_only_once_the_run_ends() {
    let (daemon, _) = accepting(RELEASE_APP);
    daemon.on("start_update", |_| ());
    let mut world = World::start(daemon);
    on_updates(&mut world);
    assert_eq!(action(&world), Some(("Update to 0.14.0".into(), false)));

    click(&mut world, "settings.updates.start");
    assert_eq!(world.daemon.sent_of("start_update").len(), 1);

    world.daemon.emit(UpdateChangedMessage {
        run: run("staging"),
        ..UpdateChangedMessage::new()
    });
    world.settle();
    assert_eq!(action(&world), Some(("Updating…".into(), true)));

    world.daemon.emit(UpdateChangedMessage {
        run: run("done"),
        ..UpdateChangedMessage::new()
    });
    world.settle();
    assert_eq!(action(&world), Some(("Update to 0.14.0".into(), false)));
}

#[test]
fn a_nightly_says_so_and_leads_back_to_releases() {
    let (daemon, stored) = accepting(&[
        ("update_install_kind", "release_app"),
        ("update_current_version", "0.20.1-nightly.20261230"),
    ]);
    let mut world = World::start(daemon);
    on_updates(&mut world);
    assert_eq!(fact(&world, "install"), "Installed as Nightly app");

    let chosen = |world: &World| {
        world
            .screen()
            .descendants(Target::key("settings.choice.update_channel"))
            .into_iter()
            .find(|n| n.role == "radio-button" && n.is("checked"))
            .and_then(|n| n.name)
    };
    assert_eq!(chosen(&world).as_deref(), Some("Nightly"));

    world
        .automate(
            "press",
            json!({"target": {"role": "radio-button", "name": "Releases"}}),
        )
        .unwrap();
    world.settle();
    assert_eq!(chosen(&world).as_deref(), Some("Releases"));
    assert_eq!(
        stored
            .lock()
            .unwrap()
            .get("update_channel")
            .map(String::as_str),
        Some("release")
    );
}

#[test]
fn an_app_machine_lists_its_home_and_itself_with_why_and_the_one_action() {
    let row = |role: &str,
               build: &str,
               reason: Option<&str>,
               detail: Option<&str>,
               action: Option<&str>| UpdateOutpostProgress {
        id: role.into(),
        name: "oma".into(),
        role: Some(attn_protocol::UpdateMachineRole::from_wire(role)),
        state: if reason.is_some() {
            attn_protocol::UpdateOutpostState::Failed
        } else {
            attn_protocol::UpdateOutpostState::Done
        },
        build: Some(format!("{build} (source git:{build}, protocol p)")),
        reason: reason.map(attn_protocol::UpdateFailureReason::from_wire),
        detail: detail.map(Into::into),
        action: action.map(Into::into),
    };
    let (daemon, _) = accepting(&[
        ("update_install_kind", "outpost"),
        ("update_current_version", "0.16.1"),
    ]);
    daemon.on("start_update", |_| ());
    daemon.on("update_outpost", |_| ());
    let mut world = World::start(daemon);
    on_updates(&mut world);
    world.daemon.emit(UpdateChangedMessage {
        run: UpdateRun {
            install_kind: "home".into(),
            outposts: vec![
                row(
                    "home",
                    "0.16.0",
                    Some("unreachable"),
                    Some("ssh: Connection timed out"),
                    Some("Update"),
                ),
                row("app_machine", "0.16.1", None, None, None),
                UpdateOutpostProgress {
                    id: "lost".into(),
                    name: "lost".into(),
                    role: Some(attn_protocol::UpdateMachineRole::Outpost),
                    state: attn_protocol::UpdateOutpostState::Failed,
                    build: Some("0.16.1 (source git:0.16.1, protocol p)".into()),
                    reason: Some(attn_protocol::UpdateFailureReason::NotBack),
                    detail: Some("did not connect on it".into()),
                    action: Some("Update outpost".into()),
                },
                UpdateOutpostProgress {
                    id: "box".into(),
                    name: "box".into(),
                    role: Some(attn_protocol::UpdateMachineRole::Outpost),
                    state: attn_protocol::UpdateOutpostState::Skipped,
                    detail: Some("Left out of this update.".into()),
                    action: Some("Update outpost".into()),
                    ..UpdateOutpostProgress::default()
                },
            ],
            ..run("failed")
        },
        ..UpdateChangedMessage::new()
    });
    world.settle();
    assert_eq!(
        fact(&world, "machine.home"),
        "oma · home unreachable: ssh: Connection timed out · on 0.16.0"
    );
    assert_eq!(
        fact(&world, "machine.app_machine"),
        "oma 0.16.1",
        "an app on another machine does not call the machine that started the run This Mac"
    );
    assert_eq!(fact(&world, "machine.box"), "box Left out of this update.");
    assert_eq!(
        fact(&world, "machine.lost"),
        "lost not back: did not connect on it · switched to 0.16.1, not confirmed"
    );
    assert_eq!(action(&world), None);
    let button = world
        .screen()
        .find(Target::key("settings.updates.machine-action.home"))
        .expect("the home row's action");
    assert!(!button.is("disabled"), "{button:?}");
    assert_eq!(
        button.name.as_deref(),
        Some("Update oma"),
        "the button names its machine"
    );
    click(&mut world, "settings.updates.machine-action.home");
    assert_eq!(world.daemon.sent_of("start_update").len(), 1);
    assert_eq!(
        named(&world, "settings.updates.machine-action.box").as_deref(),
        Some("Update outpost box"),
        "every row left behind keeps its own way to catch up"
    );
    click(&mut world, "settings.updates.machine-action.box");
    let sent = world.daemon.sent_of("update_outpost");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["id"], "box");
    assert!(
        world
            .screen()
            .find(Target::key("settings.updates.machine-action.app_machine"))
            .is_none()
    );
}

#[test]
fn update_on_a_machine_that_dials_its_home_waits_while_this_machine_builds_and_offers_it_again_after_a_failure()
 {
    let (daemon, _) = accepting(&[
        ("update_install_kind", "source"),
        ("update_current_version", "0.16.0"),
    ]);
    daemon.on("start_update", |_| ());
    let machine = Daemon::of_this_machine(&daemon).state(InitialStateMessage {
        protocol_version: Some(attn_protocol::PROTOCOL_VERSION.into()),
        ..InitialStateMessage::new()
    });
    let mut world =
        World::start_relaying(daemon.relaying_to("mac-1", "oma"), machine, (1400.0, 900.0));
    on_updates(&mut world);
    click(&mut world, "settings.updates.start");
    assert_eq!(world.daemon.sent_of("start_update").len(), 1);

    let own = |phase: &str| UpdateChangedMessage {
        run: UpdateRun {
            install_kind: "source".into(),
            created_at: Some("2026-11-29T21:01:00.000Z".into()),
            ..run(phase)
        },
        ..UpdateChangedMessage::new()
    };
    let machine = world.machine.as_ref().expect("this machine's daemon");
    machine.emit(own("preparing"));
    world.settle();
    assert_eq!(action(&world), Some(("Updating…".into(), true)));

    let machine = world.machine.as_ref().expect("this machine's daemon");
    machine.emit(own("failed"));
    world.settle();
    assert_eq!(action(&world), Some(("Update attn".into(), false)));
    assert!(world.runtime_is_at_rest());
}
