use std::path::Path;

use attn_app::whats_new::{RELEASE, SEEN_PREF};
use attn_protocol::{
    InitialStateMessage, OutpostInfo, OutpostUpdate, OutpostsUpdatedMessage, Profile, ProfileID,
    UpdateChangedMessage, UpdateOutpostProgress, UpdateRun,
};
use attn_testkit::{Daemon, Target, World};
use rune::prefs::Prefs;
use serde_json::{Value, json};

const BANNER: &str = "outpost-updates";
const HOME_BUILD: &str = "0.13.0 (source git:home, protocol current)";
const NEXT_BUILD: &str = "0.13.0 (source git:next, protocol current)";

/// Studio, on an older build, refusing the home's pinned reconnect.
fn old() -> OutpostInfo {
    OutpostInfo {
        id: "studio".into(),
        name: "Studio".into(),
        destination: "studio:7777".into(),
        state: attn_protocol::OutpostState::Refused,
        reach: attn_protocol::OutpostReach::Unreachable,
        state_since: "2026-10-26T12:00:00Z".into(),
        build: Some("0.13.0 (source git:old, protocol old)".into()),
        ..OutpostInfo::default()
    }
}

fn at(phase: &str, row: OutpostInfo) -> OutpostInfo {
    OutpostInfo {
        update: Some(OutpostUpdate {
            phase: attn_protocol::OutpostUpdatePhase::from_wire(phase),
            outcome: None,
            cause: None,
        }),
        ..row
    }
}

/// Studio after an update to the home's build that ended well.
fn done() -> OutpostInfo {
    at(
        "done",
        OutpostInfo {
            build: Some(HOME_BUILD.into()),
            state: attn_protocol::OutpostState::Connected,
            reach: attn_protocol::OutpostReach::Reachable,
            ..old()
        },
    )
}

fn named(row: OutpostInfo, id: &str, name: &str) -> OutpostInfo {
    OutpostInfo {
        id: id.into(),
        name: name.into(),
        ..row
    }
}

fn initial(outposts: Vec<OutpostInfo>, home_build: &str) -> InitialStateMessage {
    InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            ..Profile::default()
        }]),
        outposts: Some(outposts),
        home_build: Some(home_build.into()),
        ..InitialStateMessage::new()
    }
}

fn home(outposts: Vec<OutpostInfo>) -> Daemon {
    Daemon::scripted().state(initial(outposts, HOME_BUILD))
}

/// The app launched on `prefs`, the file a later launch reads again, past this release's
/// tour.
fn launch(daemon: Daemon, prefs: &Path) -> World {
    let mut opened = Prefs::at(prefs);
    opened.set(SEEN_PREF, &RELEASE.to_owned()).unwrap();
    World::start_with_prefs(daemon, opened)
}

fn start(outposts: Vec<OutpostInfo>) -> (World, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let daemon = home(outposts);
    daemon.on("update_outpost", |_| ());
    (launch(daemon, &dir.path().join("prefs.json")), dir)
}

fn list(world: &mut World, outposts: Vec<OutpostInfo>) {
    world.daemon.emit(OutpostsUpdatedMessage {
        outposts,
        ..OutpostsUpdatedMessage::new()
    });
    world.settle();
}

/// What the band reads, its parts in order; `None` while it is hidden.
fn banner(world: &World) -> Option<String> {
    world.screen().find(Target::key(BANNER))?;
    let said: Vec<String> = world
        .screen()
        .descendants(Target::key(BANNER))
        .into_iter()
        .filter(|n| n.role != "button")
        .filter_map(|n| n.name)
        .collect();
    Some(said.join(" "))
}

fn button(world: &World) -> Option<(String, bool)> {
    let node = world.screen().find(Target::key("outpost-updates.update"))?;
    Some((node.name.clone().unwrap_or_default(), node.is("disabled")))
}

fn click(world: &mut World, key: &str) {
    world.gesture(|app| app.click(Target::key(key)));
}

fn updates_sent(world: &World) -> Vec<Value> {
    world
        .daemon
        .sent_of("update_outpost")
        .iter()
        .map(|r| r["id"].clone())
        .collect()
}

#[test]
fn an_outpost_on_the_home_build_without_the_shared_host_is_offered_it_until_installed() {
    let lacking = OutpostInfo {
        build: Some(HOME_BUILD.into()),
        state: attn_protocol::OutpostState::Connected,
        reach: attn_protocol::OutpostReach::Reachable,
        host_missing: Some(true),
        ..old()
    };
    let (mut world, _prefs) = start(vec![lacking.clone()]);
    assert_eq!(
        banner(&world).as_deref(),
        Some("Studio is missing the shared terminal host.")
    );

    click(&mut world, "outpost-updates.update");
    assert_eq!(updates_sent(&world), [json!("studio")]);

    list(
        &mut world,
        vec![at(
            "done",
            OutpostInfo {
                host_missing: None,
                ..lacking
            },
        )],
    );
    assert!(banner(&world).unwrap().starts_with("Updated Studio."));
    assert_eq!(button(&world), None);
}

#[test]
fn update_outposts_updates_only_the_differing_ones_once_and_follows_each_step() {
    let current = OutpostInfo {
        build: Some(HOME_BUILD.into()),
        ..named(old(), "current", "Current")
    };
    let (mut world, _prefs) = start(vec![old(), current]);
    assert_eq!(
        banner(&world).as_deref(),
        Some("Studio runs a different build than home.")
    );

    click(&mut world, "outpost-updates.update");
    assert_eq!(updates_sent(&world), [json!("studio")]);
    for (phase, said) in [
        (
            "building",
            "Building attn for Linux. The first build takes about a minute.",
        ),
        ("sending", "Copying it over."),
        ("verifying", "Checking it runs."),
        ("restarting", "Restarting."),
    ] {
        list(&mut world, vec![at(phase, old())]);
        assert_eq!(
            banner(&world),
            Some(format!("Updating outposts. Studio: {said}"))
        );
        assert_eq!(button(&world), Some(("Updating…".into(), true)));
    }

    list(&mut world, vec![done()]);
    assert_eq!(
        banner(&world).as_deref(),
        Some("Updated Studio. Closing in 5s")
    );
    assert_eq!(button(&world), None);
    assert_eq!(updates_sent(&world).len(), 1);
}

#[test]
fn a_refused_update_says_why_in_the_band_and_can_be_tried_again() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = home(vec![old()]);
    daemon.on("update_outpost", |_| {
        json!({
            "event": "command_error",
            "cmd": "update_outpost",
            "success": false,
            "error": "outpost studio not found",
        })
    });
    let mut world = launch(daemon, &dir.path().join("prefs.json"));

    click(&mut world, "outpost-updates.update");
    assert_eq!(
        banner(&world).as_deref(),
        Some("Studio runs a different build than home. outpost studio not found")
    );
    assert_eq!(button(&world), Some(("Update outposts".into(), false)));
}

#[test]
fn a_dismissal_lasts_through_relaunches_until_the_home_build_changes() {
    let dir = tempfile::tempdir().unwrap();
    let prefs = dir.path().join("prefs.json");
    let mut world = launch(home(vec![old()]), &prefs);
    click(&mut world, "outpost-updates.dismiss");
    assert_eq!(banner(&world), None);
    drop(world);

    let world = launch(home(vec![old()]), &prefs);
    assert_eq!(banner(&world), None, "a relaunch keeps the band dismissed");
    world.daemon.emit(initial(vec![old()], NEXT_BUILD));
    let mut world = world;
    world.settle();
    assert_eq!(
        banner(&world).as_deref(),
        Some("Studio runs a different build than home.")
    );
}

/// The home's update to its own build, with Studio in `state`.
fn updating_studio(phase: &str, state: &str) -> UpdateRun {
    UpdateRun {
        id: "run".into(),
        phase: attn_protocol::UpdatePhase::from_wire(phase),
        install_kind: "source_app".into(),
        target_build: HOME_BUILD.into(),
        outposts: vec![UpdateOutpostProgress {
            id: "studio".into(),
            name: "Studio".into(),
            role: Some(attn_protocol::UpdateMachineRole::Outpost),
            state: attn_protocol::UpdateOutpostState::from_wire(state),
            ..UpdateOutpostProgress::default()
        }],
        ..UpdateRun::default()
    }
}

fn show_run(world: &mut World, run: UpdateRun) {
    world.daemon.emit(UpdateChangedMessage {
        event: "update_changed".into(),
        run,
    });
    world.settle();
}

#[test]
fn an_outpost_that_an_update_is_bringing_along_is_not_offered_that_update() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = initial(vec![old()], HOME_BUILD);
    state.update_run = Some(updating_studio("home_restarted", "staged"));
    let daemon = Daemon::scripted().state(state);
    let mut world = launch(daemon, &dir.path().join("prefs.json"));
    assert_eq!(banner(&world), None, "right after the home restarted");

    show_run(&mut world, updating_studio("outposts", "switching"));
    assert_eq!(banner(&world), None, "while Studio starts");

    show_run(&mut world, updating_studio("done", "skipped"));
    assert_eq!(
        banner(&world).as_deref(),
        Some("Studio runs a different build than home."),
        "once the update ended without Studio"
    );
}
