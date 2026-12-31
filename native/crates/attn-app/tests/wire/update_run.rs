use std::collections::BTreeMap;
use std::time::Duration;

use attn_app::Action;
use attn_protocol::{
    InitialStateMessage, OutpostInfo, OutpostUpdate, OutpostsUpdatedMessage,
    StartUpdateResultMessage, UpdateChangedMessage, UpdateOutpostProgress, UpdateRun,
};
use attn_testkit::{Target, World, message};
use rune::Key;

use super::queue::one_desktop;
use super::sidebar::{chord, session};

const BANNER: &str = "update-run";

fn outpost(id: &str, name: &str, state: &str, detail: Option<&str>) -> UpdateOutpostProgress {
    UpdateOutpostProgress {
        id: id.into(),
        name: name.into(),
        state: attn_protocol::UpdateOutpostState::from_wire(state),
        detail: detail.map(Into::into),
        ..UpdateOutpostProgress::default()
    }
}

/// A row of a run this app machine keeps for its home.
fn machine(
    role: &str,
    state: &str,
    build: &str,
    reason: Option<&str>,
    detail: Option<&str>,
    action: Option<&str>,
) -> UpdateOutpostProgress {
    UpdateOutpostProgress {
        id: role.into(),
        name: "oma".into(),
        role: Some(attn_protocol::UpdateMachineRole::from_wire(role)),
        state: attn_protocol::UpdateOutpostState::from_wire(state),
        build: Some(format!("{build} (source git:{build}, protocol p)")),
        reason: reason.map(attn_protocol::UpdateFailureReason::from_wire),
        detail: detail.map(Into::into),
        action: action.map(Into::into),
    }
}

fn home_run(phase: &str, rows: Vec<UpdateOutpostProgress>) -> UpdateRun {
    UpdateRun {
        install_kind: "home".into(),
        target_build: "0.16.1 (source git:0.16.1, protocol p)".into(),
        ..run("h1", phase, rows)
    }
}

fn run(id: &str, phase: &str, outposts: Vec<UpdateOutpostProgress>) -> UpdateRun {
    UpdateRun {
        id: id.into(),
        install_kind: "release_app".into(),
        log_path: format!("/tmp/{id}.log"),
        phase: attn_protocol::UpdatePhase::from_wire(phase),
        outcome: match phase {
            "done" => Some("attn is up to date.".into()),
            "failed" => Some("The update failed.".into()),
            _ => None,
        },
        outposts,
        ..UpdateRun::default()
    }
}

fn start(settings: &[(&str, &str)], run: Option<UpdateRun>) -> World {
    World::start(daemon(settings, run))
}

fn start_sized(settings: &[(&str, &str)], run: Option<UpdateRun>, size: (f32, f32)) -> World {
    World::start_sized(daemon(settings, run), size)
}

fn daemon(settings: &[(&str, &str)], run: Option<UpdateRun>) -> attn_testkit::Daemon {
    let mut state: InitialStateMessage = one_desktop(vec![session("s1", "idle")]);
    state.settings = Some(
        settings
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect::<BTreeMap<_, _>>(),
    );
    state.update_run = run;
    state.home_build = Some("0.16.1 (source git:0.16.1, protocol p)".into());
    let daemon = super::palette::daemon(state, vec![]);
    daemon.on("start_update", |_| ());
    daemon
}

fn showing(run: UpdateRun) -> World {
    start(&[], Some(run))
}

fn change(world: &mut World, run: UpdateRun) {
    world.daemon.emit(UpdateChangedMessage {
        run,
        ..UpdateChangedMessage::new()
    });
    world.settle();
}

fn has(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn name(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key)).and_then(|n| n.name)
}

fn click(world: &mut World, key: &str) {
    world.gesture(|app| app.click(Target::key(key)));
}

fn press(world: &mut World, key: Key) {
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key,
            mods: rune::Mods::default(),
        })
    });
}

fn tab_to(world: &mut World, key: &str) {
    for _ in 0..40 {
        if world.screen().focused().and_then(|n| n.key).as_deref() == Some(key) {
            return;
        }
        press(world, Key::Tab);
    }
    panic!("Tab never reaches {key}");
}

fn without_outposts(world: &World) -> Vec<Option<Vec<String>>> {
    world
        .daemon
        .sent_of("start_update")
        .iter()
        .map(|r| {
            r["without_outposts"].as_array().map(|ids| {
                ids.iter()
                    .map(|id| id.as_str().unwrap().to_owned())
                    .collect()
            })
        })
        .collect()
}

#[test]
fn a_running_update_shows_its_phase_and_each_outposts_step_and_cannot_be_dismissed() {
    let mut world = showing(run(
        "r1",
        "outposts",
        vec![
            outpost("o1", "builder", "staging", Some("downloading")),
            outpost("o2", "gpu", "switching", None),
        ],
    ));

    assert_eq!(name(&world, BANNER).as_deref(), Some("attn update"));
    assert_eq!(
        name(&world, "update-run.text").as_deref(),
        Some("Finishing up.")
    );
    assert_eq!(
        name(&world, "update-run.outpost.o1").as_deref(),
        Some("builder: Downloading attn for Linux.")
    );
    assert_eq!(
        name(&world, "update-run.outpost.o2").as_deref(),
        Some("gpu: Switching to the new build.")
    );
    assert!(!has(&world, "update-run.dismiss"));
    assert!(!has(&world, "update-run.retry"));

    change(&mut world, run("r1", "applying", vec![]));
    assert_eq!(
        name(&world, "update-run.text").as_deref(),
        Some("Installing the update. attn will restart; your agents keep running.")
    );
}

#[test]
fn a_failed_run_retries_whole_or_without_the_outpost_that_failed() {
    let mut world = showing(run(
        "r1",
        "failed",
        vec![
            outpost("o1", "builder", "failed", Some("ssh: connection refused")),
            outpost("o2", "gpu", "done", None),
        ],
    ));
    assert_eq!(
        name(&world, "update-run.text").as_deref(),
        Some("The update failed.")
    );
    assert!(!has(&world, "update-run.outpost.o1"));
    assert_eq!(
        name(&world, "update-run.without").as_deref(),
        Some("Update without builder")
    );

    click(&mut world, "update-run.retry");
    click(&mut world, "update-run.without");

    assert_eq!(
        without_outposts(&world),
        [None, Some(vec!["o1".to_owned()])]
    );
}

#[test]
fn the_palette_updates_attn_where_the_daemon_can_update_it_and_says_why_it_was_refused() {
    let updatable = [("update_install_kind", "release_app")];
    let mut world = start(&updatable, None);
    world.daemon.on("start_update", |_| {
        message(StartUpdateResultMessage {
            success: false,
            error: Some("attn is already up to date".into()),
            ..StartUpdateResultMessage::new()
        })
    });
    open_palette_on(&mut world, "update attn");
    assert!(has(&world, "palette.row.command:update-attn"));
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key: Key::Enter,
            mods: rune::Mods::default(),
        })
    });
    assert_eq!(without_outposts(&world), [None]);
    assert_eq!(
        name(&world, "notice.text").as_deref(),
        Some("attn is already up to date")
    );

    let mut world = start(&[("update_install_kind", "outpost")], None);
    open_palette_on(&mut world, "update attn");
    assert!(!has(&world, "palette.row.command:update-attn"));
}

fn open_palette_on(world: &mut World, query: &str) {
    world.gesture(|app| app.key(chord(Action::UiCommandPalette)));
    world.gesture(|app| app.type_text(query));
}

const NO_SPACE: &str = "cat: write error: No space left on device";

/// A run that could not stage `hosts`, worded as the daemon words it.
fn could_not_stage(hosts: &[&str]) -> UpdateRun {
    let each: Vec<String> = hosts.iter().map(|h| format!("{h}: {NO_SPACE}")).collect();
    let outposts = hosts
        .iter()
        .enumerate()
        .map(|(i, h)| outpost(&format!("o{i}"), h, "failed", Some(NO_SPACE)))
        .collect();
    UpdateRun {
        outcome: Some(format!(
            "could not stage {}. attn did not restart. Log: /Users/sam/.attn/update/run-20261119.log",
            each.join("; ")
        )),
        ..run("r1", "failed", outposts)
    }
}

/// The smallest window at the largest text size, and its height under the title bar in the
/// points it lays out in: 600 / 1.5 - 40.
const SMALLEST: (f32, f32) = (800.0, 600.0);
#[test]
fn a_clamped_failure_at_rest_asks_for_no_frame_and_commits_nothing() {
    let mut world = start_sized(
        &[("uiScale", "1.5")],
        Some(could_not_stage(&[
            "build-linux-primary.us-east-1.example.dev",
            "ci-runner-07.build-and-validation.platform.example.org",
            "studio",
        ])),
        SMALLEST,
    );
    assert!(has(&world, "update-run.details"));
    world.gesture(|_| {});
    assert!(world.runtime_is_at_rest());
    let (commits, paints) = (world.runtime().stats.commits, world.runtime().paint_count());
    for _ in 0..5 {
        world.gesture(|_| {});
    }
    assert_eq!(
        (world.runtime().stats.commits, world.runtime().paint_count()),
        (commits, paints),
        "a resting banner went on committing or painting"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn desktop_chords_switch_desktops_from_every_control_of_a_banner() {
    let mut state: InitialStateMessage = one_desktop(vec![session("s1", "idle")]);
    let mut second = super::sidebar::desktop("d2", "b", "Second", vec![]);
    second.shortcut_slot = Some(2);
    state.desktops.get_or_insert_default().push(second);
    state.settings = Some([("uiScale".to_owned(), "1.5".to_owned())].into());
    state.update_run = Some(could_not_stage(&[
        "build-linux-primary.us-east-1.example.dev",
        "ci-runner-07.build-and-validation.platform.example.org",
        "studio",
    ]));
    let daemon = super::palette::daemon(state, vec![]);
    let mut world = World::start_sized(daemon, SMALLEST);
    world.gesture(|app| app.runtime.set_full_keyboard_access(true));
    for control in [
        "update-run.retry",
        "update-run.without",
        "update-run.details",
        "update-run.dismiss",
    ] {
        tab_to(&mut world, control);
        for action in [Action::SessionNext, Action::SessionPrev] {
            let sent = world.daemon.sent_of("desktop_set_current").len();
            let keys = chord(action.clone());
            world.gesture(|app| app.key(keys));
            assert_eq!(
                world.daemon.sent_of("desktop_set_current").len(),
                sent + 1,
                "{} switched no desktop from {control}",
                action.id()
            );
        }
    }
}

#[test]
fn a_machine_that_dials_its_home_shows_its_own_build_and_its_failure_until_the_home_runs_a_later_update()
 {
    let at = |minute: u32| Some(format!("2026-11-29T21:{minute:02}:00.000Z"));
    let home = daemon(
        &[],
        Some(UpdateRun {
            created_at: at(0),
            ..run("h0", "done", vec![])
        }),
    );
    let here = attn_testkit::Daemon::of_this_machine(&home).state(InitialStateMessage {
        protocol_version: Some(attn_protocol::PROTOCOL_VERSION.into()),
        ..InitialStateMessage::new()
    });
    let mut world = World::start_relaying(home.relaying_to("mac-1", "oma"), here, (1400.0, 900.0));
    let own = |phase: &str, rows: Vec<UpdateOutpostProgress>| UpdateChangedMessage {
        run: UpdateRun {
            install_kind: "source".into(),
            created_at: at(1),
            ..run("mac-run", phase, rows)
        },
        ..UpdateChangedMessage::new()
    };
    let here = world.machine.as_ref().expect("this machine's daemon");
    here.emit(own("preparing", vec![]));
    world.settle();
    assert_eq!(
        name(&world, "update-run.text").as_deref(),
        Some("Building the update.")
    );

    let here = world.machine.as_ref().expect("this machine's daemon");
    here.emit(own(
        "staging",
        vec![machine(
            "home",
            "staging",
            "0.16.0",
            None,
            Some("sending"),
            None,
        )],
    ));
    world.settle();
    assert_eq!(
        name(&world, "update-run.outpost.home").as_deref(),
        Some("oma: Copying it over.")
    );

    let here = world.machine.as_ref().expect("this machine's daemon");
    here.emit(own("failed", vec![]));
    world.settle();
    assert_eq!(
        name(&world, "update-run.text").as_deref(),
        Some("The update failed."),
        "the home answers throughout, and the failure is this machine's"
    );

    change(
        &mut world,
        UpdateRun {
            install_kind: "fleet".into(),
            created_at: at(5),
            target_build: "0.16.1 (source git:0.16.1, protocol p)".into(),
            ..run(
                "fleet",
                "applying",
                vec![machine("home", "staged", "0.16.0", None, None, None)],
            )
        },
    );
    assert_eq!(
        name(&world, "update-run.text").as_deref(),
        Some("Updating oma to 0.16.1")
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_outpost_the_home_could_not_update_keeps_the_app_machines_banner_open_and_names_it() {
    let mut box_row = outpost(
        "o1",
        "box",
        "skipped",
        Some("Unreachable: ssh: Connection timed out"),
    );
    box_row.role = Some(attn_protocol::UpdateMachineRole::Outpost);
    box_row.reason = Some(attn_protocol::UpdateFailureReason::Unreachable);
    box_row.action = Some("Update outpost".into());
    let left_behind = |box_row: UpdateOutpostProgress| {
        home_run(
            "done",
            vec![
                machine("home", "done", "0.16.1", None, None, None),
                machine("app_machine", "done", "0.16.1", None, None, None),
                UpdateOutpostProgress {
                    role: Some(attn_protocol::UpdateMachineRole::Outpost),
                    ..outpost(
                        "dialer",
                        "dialer",
                        "skipped",
                        Some("It dials this home; update attn on that machine."),
                    )
                },
                box_row,
            ],
        )
    };
    let mut world = showing(left_behind(box_row.clone()));
    assert_eq!(
        name(&world, "update-run.text").as_deref(),
        Some("Updated oma; box stays on its build."),
        "the banner names the outpost it can update before one it cannot"
    );
    assert_eq!(
        name(&world, "update-run.note").as_deref(),
        Some("Unreachable: ssh: Connection timed out")
    );
    assert!(!has(&world, "update-run.countdown"));
    assert_eq!(
        name(&world, "update-run.action").as_deref(),
        Some("Update outpost")
    );
    click(&mut world, "update-run.action");
    let sent = world.daemon.sent_of("update_outpost");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["id"], "o1");

    box_row.state = attn_protocol::UpdateOutpostState::Failed;
    box_row.reason = Some(attn_protocol::UpdateFailureReason::NotBack);
    box_row.detail = Some("switched to 0.16.1 and did not connect on it within 1m0s".into());
    box_row.build = Some("0.16.1 (source git:0.16.1, protocol p)".into());
    change(&mut world, left_behind(box_row));
    assert_eq!(
        name(&world, "update-run.text").as_deref(),
        Some("Updated oma; box switched and did not connect again.")
    );
}

#[test]
fn a_home_update_cut_after_its_rows_finished_says_it_failed_and_why() {
    let world = showing(UpdateRun {
        outcome: Some("the update was interrupted: attn restarted before it finished".into()),
        ..home_run(
            "failed",
            vec![
                machine("home", "done", "0.16.1", None, None, None),
                machine("app_machine", "done", "0.16.1", None, None, None),
            ],
        )
    });
    assert_eq!(
        name(&world, "update-run.text").as_deref(),
        Some("Update failed.")
    );
    assert_eq!(
        name(&world, "update-run.note").as_deref(),
        Some("the update was interrupted: attn restarted before it finished")
    );
    assert!(!has(&world, "update-run.action"));
}

#[test]
fn an_outpost_that_did_not_come_back_can_be_updated_from_the_banner_unless_it_already_is() {
    let mut row = outpost("o1", "box", "failed", Some("did not connect again"));
    row.reason = Some(attn_protocol::UpdateFailureReason::NotBack);
    row.action = Some("Update outpost".into());
    let mut world = showing(run("r1", "done", vec![row]));
    assert_eq!(
        name(&world, "update-run.action").as_deref(),
        Some("Update outpost")
    );
    let away = |world: &mut World, update: Option<&str>| {
        world.daemon.emit(OutpostsUpdatedMessage {
            outposts: vec![OutpostInfo {
                id: "o1".into(),
                name: "box".into(),
                state: attn_protocol::OutpostState::Lost,
                build: Some("0.0.1 (source git:old, protocol p)".into()),
                update: update.map(|phase| OutpostUpdate {
                    phase: attn_protocol::OutpostUpdatePhase::from_wire(phase),
                    ..OutpostUpdate::default()
                }),
                ..OutpostInfo::default()
            }],
            ..OutpostsUpdatedMessage::new()
        });
        world.settle();
        (
            has(world, "update-run.action"),
            has(world, "outpost-updates.update"),
        )
    };
    assert_eq!(away(&mut world, None), (true, false));
    click(&mut world, "update-run.action");
    assert_eq!(world.daemon.sent_of("update_outpost")[0]["id"], "o1");
    assert!(!away(&mut world, Some("sending")).0);
    assert_eq!(away(&mut world, Some("failed")), (false, true));

    change(
        &mut world,
        run("r1", "done", vec![outpost("o1", "box", "done", None)]),
    );
    assert!(!has(&world, "update-run.action"));
    assert!(has(&world, "update-run.countdown"));
}
