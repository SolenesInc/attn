use std::collections::BTreeMap;

use attn_protocol::{
    ModelCosts, ModelCostsResultEvent, NoticeRunCost, SettingsUpdatedMessage, TaskCost,
};
use attn_testkit::{Request, Target, World, message};
use serde_json::Value;

use super::{accepting, click, open, rest, state};

const NAV: &str = "settings.nav.costs";

fn task(task: &str, purpose: Option<&str>, calls: i64, usd: f64, unpriced: bool) -> TaskCost {
    TaskCost {
        task: task.into(),
        purpose: purpose.map(str::to_owned),
        calls,
        tokens_in: calls * 1_200,
        tokens_out: calls * 30,
        cost_usd: usd,
        has_unpriced_usage: unpriced,
    }
}

fn answering(notice_runs: Option<NoticeRunCost>) -> impl Fn(&Request) -> Value + Send + 'static {
    move |r| {
        message(ModelCostsResultEvent {
            request_id: r["request_id"].as_str().map(str::to_owned),
            success: true,
            model_costs: Some(ModelCosts {
                days: r["days"].as_i64().unwrap(),
                tasks: vec![
                    task("session-activity", None, 96, 0.42, false),
                    task("classifier", None, 412, 0.31, false),
                    task("paired-sender", Some("dictation"), 54, 0.09, true),
                ],
                notice_runs: notice_runs.clone(),
            }),
            ..ModelCostsResultEvent::new()
        })
    }
}

fn label(world: &World, key: &str) -> String {
    world
        .screen()
        .get(Target::key(key))
        .name
        .unwrap_or_default()
}

fn shows(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn asked_days(world: &World) -> Vec<i64> {
    world
        .daemon
        .sent_of("model_costs")
        .iter()
        .map(|r| r["days"].as_i64().unwrap())
        .collect()
}

fn has_all(said: &str, parts: &[&str]) {
    for part in parts {
        assert!(said.contains(part), "{part} missing from {said:?}");
    }
}

#[test]
fn the_costs_page_shows_only_while_the_supervisor_is_on_and_draws_the_daemons_costs() {
    let (daemon, _) = accepting(&[]);
    daemon.on(
        "model_costs",
        answering(Some(NoticeRunCost {
            runs: 9,
            agents: 6,
            tokens_in: 80_000,
            tokens_out: 4_000,
            cost_usd: 1.4,
            has_unpriced_usage: false,
        })),
    );
    let mut world = World::start(daemon);
    open(&mut world);
    assert!(
        !shows(&world, NAV),
        "Costs is in Settings while attention_supervisor is off"
    );

    click(&mut world, "settings.nav.experimental");
    click(&mut world, "settings.feature.attention_supervisor");
    assert!(
        shows(&world, NAV),
        "Costs is missing once attention_supervisor is on"
    );
    click(&mut world, NAV);
    assert_eq!(asked_days(&world), [7]);

    has_all(
        &label(&world, "settings.costs.task.session-activity"),
        &["Session activity", "96", "$0.42"],
    );
    has_all(
        &label(&world, "settings.costs.task.classifier"),
        &["State classifier", "412", "506,760", "$0.31"],
    );
    has_all(
        &label(&world, "settings.costs.task.paired-sender.dictation"),
        &["Paired senders · dictation", "54", "$0.09*"],
    );
    assert_eq!(label(&world, "settings.costs.notice-runs.runs"), "9");
    assert_eq!(label(&world, "settings.costs.notice-runs.agents"), "6");
    assert_eq!(label(&world, "settings.costs.notice-runs.cost"), "$1.40");

    click(&mut world, "settings.costs.stretch.30");
    assert_eq!(asked_days(&world), [7, 30]);
    rest(&mut world);

    let off = BTreeMap::from([("attention_supervisor".to_owned(), "false".to_owned())]);
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(off),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    assert!(
        !shows(&world, NAV),
        "Costs stays in Settings after attention_supervisor went off"
    );
    assert_eq!(state(&mut world)["activeSection"], "agents");
}

#[test]
fn a_stretch_with_no_model_calls_says_so_and_the_notice_runs_show_only_when_the_daemon_sends_them()
{
    let (daemon, _) = accepting(&[("attention_supervisor", "true")]);
    daemon.on("model_costs", |r: &Request| {
        message(ModelCostsResultEvent {
            request_id: r["request_id"].as_str().map(str::to_owned),
            success: true,
            model_costs: Some(ModelCosts {
                days: 7,
                ..ModelCosts::default()
            }),
            ..ModelCostsResultEvent::new()
        })
    });
    let mut world = World::start(daemon);
    open(&mut world);
    click(&mut world, NAV);
    assert_eq!(
        label(&world, "settings.costs.tasks.empty"),
        "No model calls in the last 7 days."
    );
    assert!(!shows(&world, "settings.costs.notice-runs.part"));
    rest(&mut world);
}
