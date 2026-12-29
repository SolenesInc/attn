use attn_protocol::{ModelCosts, ModelCostsResultEvent, NoticeRunCost, TaskCost};
use attn_testkit::{World, message};
use rune::Key;

use super::{accepting, click, named, open, press, rest, tab_to};

fn task(name: &str, cost_usd: f64, unpriced: bool) -> TaskCost {
    TaskCost {
        task: name.into(),
        calls: 12,
        tokens_in: 4_000,
        tokens_out: 1_200,
        cost_usd,
        has_unpriced_usage: unpriced,
        ..TaskCost::default()
    }
}

fn on_costs(costs: ModelCosts) -> World {
    let (daemon, _) = accepting(&[]);
    daemon.on("model_costs", move |r| {
        let days = r["days"].as_i64().unwrap_or(costs.days);
        message(ModelCostsResultEvent {
            request_id: r["request_id"].as_str().map(str::to_owned),
            success: true,
            model_costs: Some(ModelCosts {
                days,
                ..costs.clone()
            }),
            ..ModelCostsResultEvent::new()
        })
    });
    let mut world = World::start(daemon);
    open(&mut world);
    click(&mut world, "settings.nav.costs");
    world
}

#[test]
fn unpriced_notice_runs_explain_the_star_even_when_every_model_call_is_priced() {
    let mut world = on_costs(ModelCosts {
        days: 7,
        tasks: vec![task("attention-supervisor", 0.42, false)],
        notice_runs: Some(NoticeRunCost {
            runs: 3,
            agents: 2,
            tokens_in: 12_000,
            tokens_out: 3_000,
            cost_usd: 0.15,
            has_unpriced_usage: true,
        }),
    });

    assert_eq!(
        named(&world, "settings.costs.notice-runs.cost").as_deref(),
        Some("$0.15*")
    );
    assert!(
        named(&world, "settings.costs.notice-runs.part")
            .as_deref()
            .is_some_and(|label| label.contains('*')),
        "unpriced notice runs show a star legend in the card header"
    );
    assert!(
        named(&world, "settings.costs.tasks.part")
            .as_deref()
            .is_some_and(|label| !label.contains('*')),
        "priced model calls show no star legend"
    );

    click(&mut world, "settings.costs.stretch.1");
    assert_eq!(
        world
            .daemon
            .sent_of("model_costs")
            .last()
            .and_then(|r| r["days"].as_i64()),
        Some(1)
    );
    world.gesture(|app| app.runtime.set_full_keyboard_access(true));
    tab_to(&mut world, "settings.costs.stretch.1");
    press(&mut world, Key::Right);
    press(&mut world, Key::Right);
    assert_eq!(
        world
            .daemon
            .sent_of("model_costs")
            .last()
            .and_then(|r| r["days"].as_i64()),
        Some(30)
    );
    rest(&mut world);
}

#[test]
fn unpriced_model_calls_show_their_legend_without_marking_priced_notice_runs() {
    let mut world = on_costs(ModelCosts {
        days: 7,
        tasks: vec![task("session-title", 0.08, true)],
        notice_runs: Some(NoticeRunCost {
            runs: 2,
            agents: 1,
            tokens_in: 5_000,
            tokens_out: 1_000,
            cost_usd: 0.04,
            has_unpriced_usage: false,
        }),
    });

    assert!(
        named(&world, "settings.costs.tasks.part")
            .as_deref()
            .is_some_and(|label| label.contains('*')),
        "unpriced model calls show a star legend in the card header"
    );
    assert_eq!(
        named(&world, "settings.costs.notice-runs.cost").as_deref(),
        Some("$0.04")
    );
    assert!(
        named(&world, "settings.costs.notice-runs.part")
            .as_deref()
            .is_some_and(|label| !label.contains('*')),
        "priced notice runs show no star legend"
    );
    rest(&mut world);
}
