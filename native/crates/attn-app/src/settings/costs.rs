use attn_protocol::{
    ModelCosts, ModelCostsMessage, ModelCostsResultEvent, NoticeRunCost, TaskCost,
};
use attn_ui::Tokens;
use attn_ui::blocks::{
    Block, Facts, Notice, SettingGroup, SettingItem, Status, Table, TableColumns, TableRow,
};
use attn_ui::system::{self, Segment, Segmented};
use rune::{El, Tx};

use super::bus::count;
use crate::State;
use crate::desktop::usage::dollars;

const STRETCHES: [(i64, &str); 3] = [(1, "Last day"), (7, "Last 7 days"), (30, "Last 30 days")];

/// The width of a number column: the widest a month reaches, "48,213,004" tokens, 10
/// characters of Mono at about 7.1 points each in the tour, 71 points, with room to spare.
const NUMBER_W: f32 = 96.0;

pub(crate) struct Costs {
    days: i64,
    costs: Option<ModelCosts>,
    error: Option<String>,
    epoch: u64,
}

impl Default for Costs {
    fn default() -> Self {
        Costs {
            days: 7,
            costs: None,
            error: None,
            epoch: 0,
        }
    }
}

fn shown(state: &State) -> bool {
    super::is_open(state) && state.window.settings.section == super::Section::Costs
}

pub(super) fn arrive(state: &mut State, tx: &mut Tx) {
    if shown(state) {
        read(state, tx);
    }
}

fn read(state: &mut State, tx: &mut Tx) {
    let page = &mut state.window.settings.costs;
    page.epoch += 1;
    let (epoch, days) = (page.epoch, page.days);
    state.ask(
        |request_id| ModelCostsMessage {
            days,
            request_id: Some(request_id),
            ..ModelCostsMessage::new()
        },
        move |state, answer, _tx: &mut Tx| {
            let page = &mut state.window.settings.costs;
            if page.epoch != epoch {
                return;
            }
            match answer
                .outcome()
                .map(|reply| reply.parse::<ModelCostsResultEvent>())
            {
                Ok(Some(ModelCostsResultEvent {
                    model_costs: Some(costs),
                    ..
                })) => {
                    page.costs = Some(costs);
                    page.error = None;
                }
                Ok(_) => page.error = Some("Could not read what the model calls cost".into()),
                Err(why) => page.error = Some(why),
            }
        },
        tx,
    );
}

fn choose(state: &mut State, days: i64, tx: &mut Tx) {
    if state.window.settings.costs.days != days {
        state.window.settings.costs.days = days;
        read(state, tx);
    }
}

pub(super) fn stretch(state: &State, t: &Tokens) -> El {
    let days = state.window.settings.costs.days;
    El::from(
        Segmented::new("settings.costs.stretch", "Stretch")
            .options(STRETCHES.into_iter().map(|(n, name)| {
                Segment::new(format!("settings.costs.stretch.{n}"), name)
                    .chosen(n == days)
                    .on_press(move |state: &mut State, tx: &mut Tx| choose(state, n, tx))
            }))
            .build(t),
    )
}

fn priced(usd: f64, unpriced: bool) -> String {
    format!("{}{}", dollars(usd), if unpriced { "*" } else { "" })
}

fn task_name(cost: &TaskCost) -> String {
    let name = match cost.task.as_str() {
        "classifier" => "State classifier",
        "session-title" => "Session titles",
        "session-activity" => "Session activity",
        "attention-supervisor" => "Attention supervisor",
        "session-instructions" => "Session instructions",
        "paired-sender" => "Paired senders",
        other => other,
    };
    match &cost.purpose {
        Some(purpose) => format!("{name} · {purpose}"),
        None => name.to_owned(),
    }
}

fn task_key(cost: &TaskCost) -> String {
    match &cost.purpose {
        Some(purpose) => format!("settings.costs.task.{}.{purpose}", cost.task),
        None => format!("settings.costs.task.{}", cost.task),
    }
}

fn stretch_words(days: i64) -> String {
    match days {
        1 => "the last day".to_owned(),
        n => format!("the last {n} days"),
    }
}

fn tasks(costs: &ModelCosts, t: &Tokens) -> Block {
    let mut group = SettingGroup::new("settings.costs.tasks.part", "attn's model calls");
    if costs.tasks.iter().any(|task| task.has_unpriced_usage) {
        group = group.aside("* excludes unpriced calls");
    }
    if costs.tasks.is_empty() {
        return group
            .row(SettingItem::empty(
                "settings.costs.tasks.empty",
                format!("No model calls in {}.", stretch_words(costs.days)),
            ))
            .build(t);
    }
    let mut columns = TableColumns::new("Task");
    let calls = columns.fixed_end("Calls", NUMBER_W);
    let tokens = columns.fixed_end("Tokens", NUMBER_W);
    let cost = columns.fixed_end("Cost", NUMBER_W);
    let rows = costs.tasks.iter().map(|task| {
        TableRow::<State>::still(task_key(task), task_name(task))
            .cell(calls, count(task.calls))
            .cell(tokens, count(task.tokens_in + task.tokens_out))
            .cell(cost, priced(task.cost_usd, task.has_unpriced_usage))
    });
    group
        .row(SettingItem::block(
            "settings.costs.tasks.row",
            Table::new("settings.costs.tasks", columns)
                .compact()
                .named("attn's model calls")
                .rows(rows)
                .build(t),
        ))
        .build(t)
}

fn notice_runs(runs: &NoticeRunCost, days: i64, t: &Tokens) -> Block {
    let mut group = SettingGroup::new(
        "settings.costs.notice-runs.part",
        "Runs the supervisor's notices started",
    )
    .description("Counted separately from supervisor calls.");
    if runs.runs > 0 && runs.has_unpriced_usage {
        group = group.aside("* excludes unpriced usage");
    }
    if runs.runs == 0 {
        return group
            .row(SettingItem::empty(
                "settings.costs.notice-runs.empty",
                format!("No notice started a run in {}.", stretch_words(days)),
            ))
            .build(t);
    }
    group
        .row(SettingItem::block(
            "settings.costs.notice-runs.row",
            Facts::new("settings.costs.notice-runs")
                .tiles()
                .code("settings.costs.notice-runs.runs", "Runs", count(runs.runs))
                .code(
                    "settings.costs.notice-runs.agents",
                    "Agents",
                    count(runs.agents),
                )
                .code(
                    "settings.costs.notice-runs.tokens",
                    "Tokens",
                    count(runs.tokens_in + runs.tokens_out),
                )
                .code(
                    "settings.costs.notice-runs.cost",
                    "Cost",
                    priced(runs.cost_usd, runs.has_unpriced_usage),
                )
                .build(t),
        ))
        .build(t)
}

pub(super) fn page(state: &State, t: &Tokens) -> Vec<Block> {
    let page = &state.window.settings.costs;
    let Some(costs) = &page.costs else {
        return vec![match &page.error {
            Some(error) => Notice::warn("settings.costs.error", error.clone())
                .action(
                    system::Button::new("Try again")
                        .on_press(read)
                        .build(t)
                        .key("settings.costs.try-again"),
                )
                .build(t),
            None => Status::new(
                "settings.costs.loading",
                "Reading the model call log…",
                true,
            )
            .build(t),
        }];
    };
    let mut blocks = Vec::new();
    if let Some(error) = &page.error {
        blocks.push(Notice::warn("settings.costs.error", error.clone()).build(t));
    }
    blocks.push(tasks(costs, t));
    if let Some(runs) = &costs.notice_runs {
        blocks.push(notice_runs(runs, costs.days, t));
    }
    blocks
}
