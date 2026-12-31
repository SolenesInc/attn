use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_protocol::{
    ActorView, AutomationCommand, AutomationCommandRun, AutomationDefinitionSummary,
    AutomationOutputResultMessage, AutomationRunStopResultMessage, AutomationRunSummary,
};
use attn_testkit::{Daemon, Target, World, message};

use super::{Scene, changed, click, definition, has, name, opened_with, run};

fn command() -> AutomationCommand {
    AutomationCommand {
        run: "make tidy\nmake report\n".into(),
        directory: "/tmp/work".into(),
        time_limit: "30m".into(),
    }
}

fn running(id: &str) -> AutomationRunSummary {
    AutomationRunSummary {
        state: "pending".into(),
        command: Some(AutomationCommandRun {
            running: true,
            started_at: Some("2026-12-28T09:00:00Z".into()),
            ..AutomationCommandRun::default()
        }),
        ..run(id)
    }
}

fn ended(id: &str, state: &str, exit_code: i64) -> AutomationRunSummary {
    let mut run = running(id);
    run.state = state.into();
    let command = run.command.as_mut().unwrap();
    command.running = false;
    command.ended_at = Some("2026-12-28T09:01:05Z".into());
    command.exit_code = Some(exit_code);
    run
}

fn tidy(last: AutomationRunSummary) -> AutomationDefinitionSummary {
    AutomationDefinitionSummary {
        command: Some(command()),
        changed_by: Some(ActorView {
            r#ref: attn_protocol::ActorRef::new("member:vesta"),
            name: "Vesta".into(),
        }),
        last_run: Some(last),
        ..definition(1, "Tidy")
    }
}

type Printed = Arc<Mutex<(AutomationRunSummary, String)>>;

fn prints(daemon: &Daemon, printed: &Printed) {
    let printed = printed.clone();
    daemon.on("automation_output_get", move |_| {
        let (run, output) = printed.lock().unwrap().clone();
        message(AutomationOutputResultMessage {
            success: true,
            run: Some(run),
            output: Some(output),
            ..AutomationOutputResultMessage::new()
        })
    });
}

fn reads(world: &World) -> usize {
    world.daemon.sent_of("automation_output_get").len()
}

#[test]
fn a_running_command_shows_its_output_as_it_grows_and_can_be_stopped() {
    let scene = Scene::of(vec![tidy(running("r1"))]).with_runs(vec![running("r1")]);
    let printed: Printed = Arc::new(Mutex::new((running("r1"), "begun\n".into())));
    let mut world = opened_with(&scene, |daemon| {
        prints(daemon, &printed);
        daemon.on("automation_run_stop", |_| {
            message(AutomationRunStopResultMessage {
                success: true,
                ..AutomationRunStopResultMessage::new()
            })
        });
    });
    assert_eq!(
        name(&world, "automations.command.1").as_deref(),
        Some("make tidy\nmake report")
    );
    let row = world.screen().descendants(Target::key("automations.row.1"));
    let said = |words: &str| {
        row.iter()
            .any(|n| n.name.iter().any(|name| name.contains(words)))
    };
    assert!(said("last changed by Vesta"), "{row:?}");
    assert!(!has(&world, "automations.run-now.1"));
    assert_eq!(
        reads(&world),
        0,
        "an output is read before its run is opened"
    );

    click(&mut world, "automations.select.1");
    click(&mut world, "automations.run-open.r1");
    let shown = |world: &World| name(world, "automations.run-output.r1");
    assert_eq!(shown(&world).as_deref(), Some("begun"));
    printed.lock().unwrap().1 = "begun\nhalfway\n".into();
    world.advance(Duration::from_secs(1));
    assert_eq!(shown(&world).as_deref(), Some("begun\nhalfway"));

    click(&mut world, "automations.stop.1");
    assert_eq!(world.daemon.sent_of("automation_run_stop").len(), 1);
    let stopped = AutomationRunSummary {
        command: ended("r1", "cancelled", 0).command,
        ..ended("r1", "cancelled", 0)
    };
    *printed.lock().unwrap() = (
        stopped.clone(),
        "begun\n[attn: stopped on request]\n".into(),
    );
    *scene.definitions.lock().unwrap() = vec![tidy(stopped.clone())];
    *scene.runs.lock().unwrap() = vec![stopped];
    changed(&mut world);
    assert_eq!(
        shown(&world).as_deref(),
        Some("begun\n[attn: stopped on request]")
    );
    let settled = reads(&world);
    world.advance(Duration::from_secs(5));
    assert_eq!(reads(&world), settled, "an ended output is read again");
    assert!(has(&world, "automations.run-now.1"));
    assert!(!has(&world, "automations.failure.1"));
}

#[test]
fn a_failed_command_shows_its_last_lines_and_offers_to_run_again() {
    let failed = AutomationRunSummary {
        last_error: Some("exit 3".into()),
        ..ended("r1", "failed", 3)
    };
    let scene = Scene::of(vec![tidy(failed.clone())]).with_runs(vec![failed.clone()]);
    let lines: String = (1..=9).map(|line| format!("line {line}\n")).collect();
    let printed: Printed = Arc::new(Mutex::new((failed, lines)));
    let mut world = opened_with(&scene, |daemon| prints(daemon, &printed));
    assert!(has(&world, "automations.failure.1"));
    let last = name(&world, "automations.last-lines.1").unwrap();
    assert_eq!(last, "line 4\nline 5\nline 6\nline 7\nline 8\nline 9");
    assert_eq!(
        name(&world, "automations.run-now.1").as_deref(),
        Some("Run again")
    );
    click(&mut world, "automations.select.1");
    let row = name(&world, "automations.run-open.r1").unwrap();
    assert!(
        row.starts_with("failed") && row.contains("took 1m 05s · exit 3"),
        "{row}"
    );
}
